use crate::ui::{
    form::{choice_entry, choice_model, chosen, Form},
    i18n::Texts,
    rule_row::ReorderDirection,
};
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use routelane::domain::{
    find_duplicate_rule, Lane, Profile, Rule, RuleAction, RuleId, RuleSource, RuleTarget,
};
use std::{cell::RefCell, rc::Rc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetInputError {
    Empty,
    Invalid,
    Unsupported,
}

pub fn parse_rule_target(input: &str) -> Result<RuleTarget, TargetInputError> {
    let value = input.trim();
    if value.is_empty() {
        return Err(TargetInputError::Empty);
    }
    if value == "*" {
        return Ok(RuleTarget::Any);
    }
    if value.contains('*') {
        return Err(TargetInputError::Unsupported);
    }
    if let Ok(address) = value.parse() {
        return Ok(RuleTarget::Ip(address));
    }
    if let Ok(network) = value.parse::<ipnet::IpNet>() {
        return Ok(RuleTarget::Cidr(network.trunc()));
    }
    let domain = value.strip_suffix('.').unwrap_or(value);
    if domain.len() > 253
        || domain.is_empty()
        || domain.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(TargetInputError::Invalid);
    }
    Ok(RuleTarget::Domain(domain.to_ascii_lowercase()))
}

#[derive(Debug)]
pub struct RuleDraft {
    pub target: String,
    pub action: RuleAction,
}
#[derive(Debug, PartialEq, Eq)]
pub enum RuleDraftError {
    Target(TargetInputError),
    MissingLane,
    DuplicateRule,
}

pub fn validate_rule_draft(
    profile: &Profile,
    draft: &RuleDraft,
) -> Result<(RuleTarget, RuleAction), RuleDraftError> {
    validate_rule_draft_for_edit(profile, draft, None)
}

pub fn validate_rule_draft_for_edit(
    profile: &Profile,
    draft: &RuleDraft,
    editing: Option<&RuleId>,
) -> Result<(RuleTarget, RuleAction), RuleDraftError> {
    let target = parse_rule_target(&draft.target).map_err(RuleDraftError::Target)?;
    if let RuleAction::Route(id) = &draft.action {
        if !profile.lanes.iter().any(|lane| &lane.id == id) {
            return Err(RuleDraftError::MissingLane);
        }
    }
    let candidate = Rule {
        id: editing.cloned().unwrap_or_else(|| "".into()),
        enabled: true,
        priority: 0,
        source: editing
            .and_then(|id| profile.rules.iter().find(|rule| &rule.id == id))
            .map(|rule| rule.source.clone())
            .unwrap_or(RuleSource::Any),
        target: target.clone(),
        action: draft.action.clone(),
    };
    if find_duplicate_rule(profile, &candidate, editing).is_some() {
        return Err(RuleDraftError::DuplicateRule);
    }
    Ok((target, draft.action.clone()))
}

pub fn target_text(target: &RuleTarget) -> String {
    match target {
        RuleTarget::Any => "*".into(),
        RuleTarget::Domain(value) | RuleTarget::WildcardDomain(value) => value.clone(),
        RuleTarget::Ip(value) => value.to_string(),
        RuleTarget::Cidr(value) => value.to_string(),
        RuleTarget::ServicePack(value) => format!("{value:?}"),
    }
}

pub fn action_text(action: &RuleAction, lanes: &[Lane], texts: Texts) -> String {
    match action {
        RuleAction::Direct => texts.action_direct.into(),
        RuleAction::Block => texts.ux.blocked.into(),
        RuleAction::Route(id) => lanes
            .iter()
            .find(|lane| &lane.id == id)
            .map(|lane| lane.name.clone())
            .unwrap_or_else(|| texts.ux.missing_interface.into()),
    }
}

pub fn rule_matches_query(rule: &Rule, lanes: &[Lane], query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || target_text(&rule.target).to_lowercase().contains(&query)
        || matches!(&rule.action, RuleAction::Route(id) if lanes.iter().any(|lane| &lane.id == id && lane.name.to_lowercase().contains(&query)))
}

pub fn move_rule(profile: &mut Profile, id: &RuleId, direction: ReorderDirection) -> bool {
    let mut ordered = profile
        .rules
        .iter()
        .map(|rule| (rule.id.clone(), rule.priority))
        .collect::<Vec<_>>();
    ordered.sort_by(|(a, ap), (b, bp)| (ap, a.as_str()).cmp(&(bp, b.as_str())));
    let Some(index) = ordered.iter().position(|(rule_id, _)| rule_id == id) else {
        return false;
    };
    let neighbor = match direction {
        ReorderDirection::Up => index.checked_sub(1),
        ReorderDirection::Down => index.checked_add(1).filter(|i| *i < ordered.len()),
    };
    let Some(neighbor) = neighbor else {
        return false;
    };
    ordered.swap(index, neighbor);
    for (index, (id, _)) in ordered.iter().enumerate() {
        if let Some(rule) = profile.rules.iter_mut().find(|rule| &rule.id == id) {
            rule.priority = u32::try_from(index + 1)
                .expect("profile rule limit")
                .checked_mul(10)
                .expect("profile priority limit");
        }
    }
    true
}

/// The connection a form starts with: the saved one, or the only one there is.
/// With several connections the user chooses.
pub fn default_lane(saved: Option<&RuleAction>, lanes: &[Lane]) -> Option<usize> {
    match saved {
        Some(RuleAction::Route(id)) => lanes.iter().position(|lane| &lane.id == id),
        _ => (lanes.len() == 1).then_some(0),
    }
}

fn lane_missing(action: u32, lane_count: usize) -> bool {
    action == 0 && lane_count == 0
}

pub fn open_rule_editor(
    parent: &adw::ApplicationWindow,
    texts: Texts,
    profile: Rc<RefCell<Profile>>,
    editing: Option<RuleId>,
    on_save: Rc<dyn Fn(Rule) -> bool>,
) {
    let original = editing.as_ref().and_then(|id| {
        profile
            .borrow()
            .rules
            .iter()
            .find(|rule| &rule.id == id)
            .cloned()
    });
    let form = Form::new(
        parent,
        if editing.is_some() {
            texts.ux.edit_rule
        } else {
            texts.add_address_title
        },
        texts,
    );
    let target = gtk::Entry::builder()
        .activates_default(true)
        .placeholder_text(texts.address_placeholder)
        .text(
            &original
                .as_ref()
                .map(|rule| target_text(&rule.target))
                .unwrap_or_default(),
        )
        .build();
    target.set_widget_name("rule-target");
    let action =
        gtk::DropDown::from_strings(&[texts.action_route, texts.action_direct, texts.action_block]);
    action.set_widget_name("rule-action");
    action.set_selected(match original.as_ref().map(|rule| &rule.action) {
        Some(RuleAction::Direct) => 1,
        Some(RuleAction::Block) => 2,
        _ => 0,
    });
    let lanes = profile.borrow().lanes.clone();
    let names = lanes
        .iter()
        .map(|lane| lane.name.as_str())
        .collect::<Vec<_>>();
    let connection = gtk::DropDown::new(
        Some(&choice_model(texts.ux.choose_connection, &names)),
        None::<&gtk::Expression>,
    );
    connection.set_widget_name("rule-connection");
    connection.set_selected(choice_entry(default_lane(
        original.as_ref().map(|rule| &rule.action),
        &lanes,
    )));
    form.field(texts.rule_target_label, &target);
    form.field(texts.rule_action_label, &action);
    let connection_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let caption = gtk::Label::builder()
        .label(texts.ux.connection)
        .xalign(0.0)
        .build();
    caption.add_css_class("heading");
    connection_box.append(&caption);
    connection_box.append(&connection);
    connection.update_property(&[gtk::accessible::Property::Label(texts.ux.connection)]);
    let missing = gtk::Label::builder()
        .label(texts.ux.lane_missing_note)
        .xalign(0.0)
        .wrap(true)
        .build();
    missing.set_widget_name("lane-missing-note");
    missing.add_css_class("dim-label");
    connection_box.append(&missing);
    let lane_count = lanes.len();
    let update_connection = {
        let connection_box = connection_box.clone();
        let connection = connection.clone();
        move |action: &gtk::DropDown| {
            let no_lane = lane_missing(action.selected(), lane_count);
            connection_box.set_visible(action.selected() == 0);
            connection.set_visible(!no_lane);
            missing.set_visible(no_lane);
        }
    };
    update_connection(&action);
    form.fields.append(&connection_box);
    action.connect_selected_notify(update_connection);
    let initial_focus = target.clone();
    let submit_form = form.clone();
    let handler = form.submit.connect_clicked(move |_| {
        if !submit_form.begin_submit() {
            return;
        }
        let current = profile.borrow().clone();
        if editing
            .as_ref()
            .is_some_and(|id| !current.rules.iter().any(|rule| &rule.id == id))
        {
            submit_form.error(texts.ux.request_failed, &target);
            return;
        }
        if let Err(error) = parse_rule_target(&target.text()) {
            submit_form.error(
                if error == TargetInputError::Unsupported {
                    texts.ux.unsupported_target
                } else {
                    texts.invalid_rule_target
                },
                &target,
            );
            return;
        }
        let selected_action = match action.selected() {
            1 => RuleAction::Direct,
            2 => RuleAction::Block,
            _ => {
                let Some(lane) = chosen(&connection).and_then(|index| lanes.get(index)) else {
                    submit_form.error(texts.ux.choose_connection, &connection);
                    return;
                };
                RuleAction::Route(lane.id.clone())
            }
        };
        let draft = RuleDraft {
            target: target.text().to_string(),
            action: selected_action,
        };
        let validated = if editing.is_some() {
            validate_rule_draft_for_edit(&current, &draft, editing.as_ref())
        } else {
            validate_rule_draft(&current, &draft)
        };
        match validated {
            Ok((target_value, action)) => {
                let mut rule = original.clone().unwrap_or_else(|| Rule {
                    id: format!("rule-{}", uuid::Uuid::new_v4()).as_str().into(),
                    enabled: true,
                    priority: current
                        .rules
                        .iter()
                        .map(|r| r.priority)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(10),
                    source: RuleSource::Any,
                    target: RuleTarget::Any,
                    action: RuleAction::Direct,
                });
                rule.target = target_value;
                rule.action = action;
                if on_save(rule) {
                    submit_form.dialog.close();
                } else {
                    submit_form.error(texts.ux.request_failed, &target);
                }
            }
            Err(error) => submit_form.error(
                match error {
                    RuleDraftError::Target(TargetInputError::Unsupported) => {
                        texts.ux.unsupported_target
                    }
                    RuleDraftError::MissingLane => texts.ux.missing_interface,
                    RuleDraftError::DuplicateRule => texts.ux.duplicate_rule,
                    _ => texts.invalid_rule_target,
                },
                &target,
            ),
        }
    });
    form.disconnect_on_close(handler);
    form.dialog.present();
    initial_focus.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_form_preselects_only_the_saved_or_the_single_connection() {
        let lane = |id: &str| Lane {
            id: id.into(),
            name: id.into(),
            interface: id.into(),
            fallback_lane: None,
            failure_policy: routelane::domain::LaneFailurePolicy::Block,
        };
        let one = [lane("wifi")];
        let two = [lane("wifi"), lane("vpn")];
        assert_eq!(default_lane(None, &[]), None);
        assert_eq!(default_lane(None, &one), Some(0));
        assert_eq!(default_lane(None, &two), None, "never guess between two");
        let saved = RuleAction::Route("vpn".into());
        assert_eq!(default_lane(Some(&saved), &two), Some(1));
        assert_eq!(
            default_lane(Some(&saved), &one),
            None,
            "a missing saved connection is not replaced silently"
        );
    }

    #[test]
    fn a_direct_rule_is_listed_as_using_the_primary_not_the_system_route() {
        use crate::ui::i18n::LanguageTexts;
        use routelane::config::Language;
        assert_eq!(
            action_text(&RuleAction::Direct, &[], Language::Tr.texts()),
            "Ana bağlantıyı kullan"
        );
        assert_eq!(
            action_text(&RuleAction::Direct, &[], Language::En.texts()),
            "Use the primary connection"
        );
    }

    #[test]
    fn missing_lane_note_only_replaces_a_route_connection() {
        for (action, lanes, expected) in [(0, 0, true), (0, 1, false), (1, 0, false), (2, 0, false)]
        {
            assert_eq!(lane_missing(action, lanes), expected);
        }
        let mut profile = profile();
        profile.lanes.clear();
        assert_eq!(
            validate_rule_draft(
                &profile,
                &RuleDraft {
                    target: "example.net".into(),
                    action: RuleAction::Route("".into())
                }
            ),
            Err(RuleDraftError::MissingLane)
        );
    }

    fn profile() -> Profile {
        Profile {
            routing: Default::default(),
            id: "work".into(),
            name: "Work".into(),
            enabled: false,
            lanes: vec![],
            rules: vec![],
        }
    }
    fn rule(id: &str, priority: u32) -> Rule {
        Rule {
            id: id.into(),
            enabled: true,
            priority,
            source: RuleSource::Any,
            target: RuleTarget::Domain(format!("{id}.example")),
            action: RuleAction::Block,
        }
    }
    #[test]
    fn validates_supported_targets_without_silently_accepting_urls() {
        assert_eq!(parse_rule_target("*"), Ok(RuleTarget::Any));
        assert_eq!(
            parse_rule_target("Claude.AI"),
            Ok(RuleTarget::Domain("claude.ai".into()))
        );
        assert_eq!(
            parse_rule_target("claude.ai."),
            Ok(RuleTarget::Domain("claude.ai".into()))
        );
        assert_eq!(
            parse_rule_target("*.claude.ai"),
            Err(TargetInputError::Unsupported)
        );
        for invalid in [
            "https://claude.ai/path",
            "203.0.113.0/77",
            "a..example",
            "-bad.example",
            "example.com:443",
            "bad name",
            "999.999.999.999",
        ] {
            assert!(parse_rule_target(invalid).is_err(), "{invalid}");
        }
        assert_eq!(parse_rule_target(""), Err(TargetInputError::Empty));
        assert_eq!(
            parse_rule_target("2001:db8::1"),
            Ok(RuleTarget::Ip("2001:db8::1".parse().unwrap()))
        );
        assert_eq!(
            parse_rule_target("192.0.2.0/24"),
            Ok(RuleTarget::Cidr("192.0.2.0/24".parse().unwrap()))
        );
    }
    #[test]
    fn cidr_input_is_stored_as_its_canonical_network() {
        assert_eq!(
            parse_rule_target(" 10.65.201.25/24 "),
            Ok(RuleTarget::Cidr("10.65.201.0/24".parse().unwrap()))
        );
    }
    #[test]
    fn duplicate_rule_draft_is_rejected_before_submission() {
        let mut p = profile();
        p.rules.push(rule("existing", 10));
        let draft = RuleDraft {
            target: "Existing.Example.".into(),
            action: RuleAction::Block,
        };
        assert!(validate_rule_draft(&p, &draft).is_err());
    }
    #[test]
    fn editing_a_rule_does_not_count_itself_as_a_duplicate() {
        let mut p = profile();
        p.rules.push(rule("existing", 10));
        let draft = RuleDraft {
            target: "Existing.Example.".into(),
            action: RuleAction::Block,
        };
        assert!(validate_rule_draft_for_edit(&p, &draft, Some(&"existing".into())).is_ok());
        p.rules.push(rule("other", 20));
        let draft = RuleDraft {
            target: "other.example".into(),
            action: RuleAction::Block,
        };
        assert_eq!(
            validate_rule_draft_for_edit(&p, &draft, Some(&"existing".into())),
            Err(RuleDraftError::DuplicateRule)
        );
    }
    #[test]
    fn route_without_lane_does_not_become_direct() {
        let draft = RuleDraft {
            target: "claude.ai".into(),
            action: RuleAction::Route("missing".into()),
        };
        assert!(validate_rule_draft(&profile(), &draft).is_err());
    }
    #[test]
    fn equal_priority_move_changes_real_order_and_preserves_all_rules() {
        let mut p = profile();
        p.rules = vec![rule("a", 10), rule("b", 10), rule("c", 10)];
        assert!(move_rule(&mut p, &"c".into(), ReorderDirection::Up));
        p.rules.sort_by(Rule::execution_cmp);
        assert_eq!(
            p.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );
        assert!(!move_rule(&mut p, &"a".into(), ReorderDirection::Up));
    }
    #[test]
    fn filtered_reorder_uses_full_execution_order() {
        let mut p = profile();
        p.rules = vec![rule("a", 10), rule("b", 20), rule("c", 30)];
        assert!(rule_matches_query(&p.rules[2], &[], "c.example"));
        assert!(move_rule(&mut p, &"c".into(), ReorderDirection::Up));
        p.rules.sort_by(Rule::execution_cmp);
        assert_eq!(
            p.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );
    }

    #[test]
    fn equal_priority_move_reorders_without_dropping_application_rules() {
        let mut p = profile();
        let mut app = rule("b", 10);
        app.source = RuleSource::Application(routelane::domain::ApplicationSelector {
            desktop_id: Some("browser".into()),
            executable_path: "/usr/bin/browser".into(),
            include_children: true,
            launch: None,
        });
        p.rules = vec![rule("a", 10), app.clone(), rule("c", 10)];
        assert!(move_rule(&mut p, &"c".into(), ReorderDirection::Up));
        p.rules.sort_by(Rule::execution_cmp);
        assert_eq!(
            p.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );
        let mut retained = p.rules[2].clone();
        retained.priority = app.priority;
        assert_eq!(retained, app);
    }
}
