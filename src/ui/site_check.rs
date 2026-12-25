//! "Which connection does this site use?": a read-only question to the daemon
//! and, when the answer is not what the user wants, the next step.
use crate::ui::{
    form::Form,
    i18n::{SiteTexts, Texts},
    rule_editor::target_text,
};
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use routelane::{
    backend::DestinationExit,
    domain::{parse_host, Profile, RuleSource, RuleTarget},
    ipc::{DestinationAddress, DestinationReport, IpcError},
};
use std::{cell::RefCell, rc::Rc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextStep {
    None,
    AddRule,
    Reapply,
}

#[derive(Debug, PartialEq, Eq)]
struct SiteView {
    title: String,
    detail: String,
    /// Address, and where it goes.
    rows: Vec<(String, String)>,
    dns_differs: bool,
    next: NextStep,
}

fn exit_name(exit: &DestinationExit, profile: &Profile, texts: SiteTexts) -> String {
    match exit {
        DestinationExit::Lane { lane_id, interface } => profile
            .lanes
            .iter()
            .find(|lane| &lane.id == lane_id)
            .map_or_else(|| interface.clone(), |lane| lane.name.clone()),
        DestinationExit::System => texts.system.to_owned(),
        DestinationExit::Local => texts.local.to_owned(),
        DestinationExit::Blocked => texts.blocked.to_owned(),
    }
}

fn rule_name(address: &DestinationAddress, profile: &Profile) -> Option<String> {
    let id = address.rule_id.as_ref()?;
    profile
        .rules
        .iter()
        .find(|rule| &rule.id == id)
        .map(|rule| target_text(&rule.target))
}

fn site_view(profile: &Profile, report: &DestinationReport, texts: SiteTexts) -> SiteView {
    let own_rule = profile.rules.iter().any(|rule| {
        rule.enabled
            && rule.source == RuleSource::Any
            && match &rule.target {
                RuleTarget::Domain(domain) => domain.eq_ignore_ascii_case(&report.host),
                RuleTarget::Ip(address) => address.to_string() == report.host,
                _ => false,
            }
    });
    // Without a system answer, what the connections' DNS returned is all
    // there is to judge.
    let any_current = report.addresses.iter().any(|address| address.current);
    let judged = report
        .addresses
        .iter()
        .filter(|address| address.current || !any_current)
        .collect::<Vec<_>>();
    let unruled = judged
        .iter()
        .filter(|address| address.rule_id.is_none())
        .count();
    let shared = judged
        .iter()
        .find_map(|address| rule_name(address, profile));

    let same_exit = judged.windows(2).all(|pair| pair[0].exit == pair[1].exit);
    let title = match judged.first().map(|address| &address.exit) {
        _ if !report.active => texts.title_off.to_owned(),
        None => texts.no_answer.to_owned(),
        Some(_) if !same_exit => texts.title_mixed.to_owned(),
        Some(DestinationExit::Blocked) => texts.title_blocked.to_owned(),
        Some(DestinationExit::Local) => texts.title_local.to_owned(),
        Some(DestinationExit::System) => texts.title_system.to_owned(),
        Some(exit @ DestinationExit::Lane { lane_id, .. }) if report.stopped.contains(lane_id) => {
            texts
                .title_stopped
                .replace("{lane}", &exit_name(exit, profile, texts))
        }
        Some(exit) => texts
            .title_lane
            .replace("{lane}", &exit_name(exit, profile, texts)),
    };
    let (detail, next) = if !report.active {
        if own_rule {
            (texts.rule_waits.to_owned(), NextStep::None)
        } else {
            (texts.no_rule.to_owned(), NextStep::AddRule)
        }
    } else if own_rule && unruled > 0 {
        (texts.not_covered.to_owned(), NextStep::Reapply)
    } else if own_rule {
        (texts.own_rule.to_owned(), NextStep::None)
    } else if let Some(rule) = shared {
        (
            texts.shared_rule.replace("{rule}", &rule),
            NextStep::AddRule,
        )
    } else {
        (texts.no_rule.to_owned(), NextStep::AddRule)
    };

    let dns_differs = report.dns_differs();
    let rows = report
        .addresses
        .iter()
        .map(|address| {
            let mut parts = vec![];
            if report.active {
                let name = exit_name(&address.exit, profile, texts);
                parts.push(match &address.exit {
                    DestinationExit::Lane { lane_id, .. } if report.stopped.contains(lane_id) => {
                        format!("{name} ({})", texts.stopped)
                    }
                    _ => name,
                });
                if let Some(rule) = rule_name(address, profile) {
                    parts.push(texts.row_rule.replace("{rule}", &rule));
                }
            }
            if dns_differs || !address.current {
                let sources = report
                    .dns
                    .iter()
                    .filter(|answer| answer.addresses.contains(&address.address))
                    .map(|answer| {
                        profile
                            .lanes
                            .iter()
                            .find(|lane| lane.id == answer.lane_id)
                            .map_or(answer.interface.as_str(), |lane| lane.name.as_str())
                    })
                    .collect::<Vec<_>>();
                if !sources.is_empty() {
                    parts.push(texts.row_dns.replace("{lanes}", &sources.join(", ")));
                }
            }
            (address.address.to_string(), parts.join(" · "))
        })
        .collect();
    SiteView {
        title,
        detail,
        rows,
        dns_differs,
        next,
    }
}

type Reply = Box<dyn FnOnce(Result<DestinationReport, IpcError>)>;

/// What the dialog needs from the window.
pub struct SiteCheckActions {
    pub ask: Rc<dyn Fn(String, Reply)>,
    pub add_rule: Rc<dyn Fn(String)>,
    pub reapply: Rc<dyn Fn()>,
}

pub fn open_site_check(
    parent: &adw::ApplicationWindow,
    texts: Texts,
    profile: Profile,
    actions: SiteCheckActions,
) {
    let site = texts.site;
    let form = Form::new(parent, site.window_title, texts);
    form.submit.set_label(site.check);
    form.cancel.set_label(site.close);
    // Room for the answer: a window on screen does not grow with its content.
    form.dialog.set_default_size(480, 620);
    let entry = gtk::Entry::builder()
        .activates_default(true)
        .placeholder_text(site.placeholder)
        .build();
    entry.set_widget_name("site-check-host");
    form.field(site.field, &entry);
    // Each answer gets a new box: one that was empty when first measured keeps
    // counting a wrapped text as a single line.
    let shown = Rc::new(RefCell::new(None::<gtk::Box>));
    form.note(site.note);

    let submit_form = form.clone();
    let actions = Rc::new(actions);
    let focus = entry.clone();
    let handler = form.submit.connect_clicked(move |_| {
        if !submit_form.begin_submit() {
            return;
        }
        let Some(host) = parse_host(&entry.text()) else {
            clear(&submit_form, &shown);
            submit_form.error(site.invalid, &entry);
            return;
        };
        submit_form.feedback.set_visible(false);
        // The dialog may be closed before the answer arrives.
        let (dialog, reply_form) = (submit_form.dialog.downgrade(), submit_form.clone());
        let (shown, entry) = (shown.clone(), entry.clone());
        let (profile, reply_actions) = (profile.clone(), actions.clone());
        (actions.ask)(
            host,
            Box::new(move |reply| {
                if !dialog.upgrade().is_some_and(|dialog| dialog.is_visible()) {
                    return;
                }
                clear(&reply_form, &shown);
                match reply {
                    Ok(report) => {
                        reply_form.finish_submit();
                        let view = site_view(&profile, &report, site);
                        let result = answer(&view, &report.host, &reply_form, &reply_actions, site);
                        // Between the question and the closing note.
                        reply_form
                            .fields
                            .insert_child_after(&result, reply_form.fields.first_child().as_ref());
                        shown.replace(Some(result));
                    }
                    Err(error) => {
                        let message = match error.code.as_str() {
                            "DAEMON_RESOLUTION_FAILED" => site.no_answer,
                            "DAEMON_OTHER_USER_ACTIVE" => site.other_user,
                            _ => texts.ux.request_failed,
                        };
                        reply_form.error(message, &entry);
                    }
                }
            }),
        );
    });
    form.disconnect_on_close(handler);
    form.dialog.present();
    focus.grab_focus();
}

fn clear(form: &Form, shown: &RefCell<Option<gtk::Box>>) {
    if let Some(result) = shown.take() {
        form.fields.remove(&result);
    }
}

fn answer(
    view: &SiteView,
    host: &str,
    form: &Form,
    actions: &Rc<SiteCheckActions>,
    texts: SiteTexts,
) -> gtk::Box {
    let result = gtk::Box::new(gtk::Orientation::Vertical, 12);
    result.set_widget_name("site-check-result");
    let label = |text: &str, class: &str| {
        let label = gtk::Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();
        label.add_css_class(class);
        label
    };
    let title = label(&view.title, "title-3");
    title.set_widget_name("site-check-title");
    result.append(&title);
    let detail = label(&view.detail, "body");
    detail.set_widget_name("site-check-detail");
    result.append(&detail);
    let button = match view.next {
        NextStep::None => None,
        NextStep::AddRule => Some(texts.add_rule),
        NextStep::Reapply => Some(texts.reapply),
    };
    if let Some(text) = button {
        let button = gtk::Button::with_label(text);
        button.set_widget_name("site-check-next");
        button.set_halign(gtk::Align::Start);
        let (dialog, actions) = (form.dialog.downgrade(), actions.clone());
        let (host, next) = (host.to_owned(), view.next);
        button.connect_clicked(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
            if next == NextStep::AddRule {
                (actions.add_rule)(host.clone());
            } else {
                (actions.reapply)();
            }
        });
        result.append(&button);
    }
    if view.dns_differs {
        let note = label(texts.dns_differs, "body");
        note.set_widget_name("site-check-dns");
        result.append(&note);
    }
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    for (address, exit) in &view.rows {
        let row = adw::ActionRow::builder()
            .title(address)
            .subtitle(&glib::markup_escape_text(exit))
            .build();
        list.append(&row);
    }
    result.append(&list);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::i18n::LanguageTexts;
    use routelane::config::Language;
    use routelane::domain::{Lane, LaneFailurePolicy, Rule, RuleAction};
    use routelane::ipc::LaneAnswer;

    fn profile() -> Profile {
        let lane = |id: &str, name: &str, interface: &str| Lane {
            id: id.into(),
            name: name.into(),
            interface: interface.into(),
            fallback_lane: None,
            failure_policy: LaneFailurePolicy::Direct,
        };
        Profile {
            routing: Default::default(),
            id: "default".into(),
            name: "Default".into(),
            enabled: true,
            lanes: vec![lane("v", "VINN", "wwan0"), lane("e", "Ethernet", "eth0")],
            rules: vec![Rule {
                id: "r".into(),
                enabled: true,
                priority: 1,
                source: RuleSource::Any,
                target: RuleTarget::Domain("one.example".into()),
                action: RuleAction::Route("v".into()),
            }],
        }
    }

    fn to(address: &str, lane: Option<&str>, current: bool) -> DestinationAddress {
        DestinationAddress {
            address: address.parse().unwrap(),
            exit: lane.map_or(DestinationExit::System, |lane| DestinationExit::Lane {
                lane_id: lane.into(),
                interface: "wwan0".into(),
            }),
            rule_id: lane.map(|_| "r".into()),
            current,
        }
    }

    fn report(host: &str, addresses: Vec<DestinationAddress>) -> DestinationReport {
        DestinationReport {
            host: host.into(),
            active: true,
            addresses,
            dns: vec![],
            stopped: Default::default(),
        }
    }

    #[test]
    fn the_answer_names_the_connection_and_the_next_step() {
        for language in [Language::Tr, Language::En] {
            let texts = language.texts().site;
            let vinn = texts.title_lane.replace("{lane}", "VINN");
            let v = || to("192.0.2.1", Some("v"), true);
            let system = |current| to("192.0.2.2", None, current);
            for (host, addresses, title, detail, next) in [
                (
                    "one.example",
                    vec![v()],
                    vinn.as_str(),
                    texts.own_rule,
                    NextStep::None,
                ),
                (
                    "one.example",
                    vec![v(), system(true)],
                    texts.title_mixed,
                    texts.not_covered,
                    NextStep::Reapply,
                ),
                // Only the other connection's DNS returns the second address.
                (
                    "one.example",
                    vec![v(), system(false)],
                    &vinn,
                    texts.own_rule,
                    NextStep::None,
                ),
                (
                    "two.example",
                    vec![system(true)],
                    texts.title_system,
                    texts.no_rule,
                    NextStep::AddRule,
                ),
            ] {
                let view = site_view(&profile(), &report(host, addresses), texts);
                assert_eq!((view.title.as_str(), view.detail.as_str()), (title, detail));
                assert_eq!(view.next, next);
            }
            // A site can use a connection only because it shares an address.
            let view = site_view(&profile(), &report("two.example", vec![v()]), texts);
            assert_eq!(view.title, vinn);
            assert!(view.detail.contains("one.example"));
            assert_eq!(view.next, NextStep::AddRule);
        }
    }

    #[test]
    fn while_routing_is_off_no_connection_is_claimed() {
        let texts = Language::Tr.texts().site;
        for (host, next) in [
            ("one.example", NextStep::None),
            ("two.example", NextStep::AddRule),
        ] {
            let mut report = report(host, vec![to("192.0.2.1", None, true)]);
            report.active = false;
            let view = site_view(&profile(), &report, texts);
            assert_eq!(view.title, texts.title_off);
            assert_eq!(view.next, next);
            assert_eq!(view.rows, [("192.0.2.1".to_owned(), String::new())]);
        }
    }

    #[test]
    fn disagreeing_dns_is_shown_per_address() {
        let texts = Language::Tr.texts().site;
        let mut report = report(
            "one.example",
            vec![
                to("192.0.2.1", Some("v"), true),
                to("192.0.2.2", None, false),
            ],
        );
        report.dns = [("v", "wwan0", "192.0.2.1"), ("e", "eth0", "192.0.2.2")]
            .map(|(lane, interface, address)| LaneAnswer {
                lane_id: lane.into(),
                interface: interface.into(),
                addresses: vec![address.parse().unwrap()],
            })
            .into();
        let view = site_view(&profile(), &report, texts);
        assert!(view.dns_differs);
        assert!(view.rows[0]
            .1
            .ends_with(&texts.row_dns.replace("{lanes}", "VINN")));
        assert!(view.rows[1]
            .1
            .ends_with(&texts.row_dns.replace("{lanes}", "Ethernet")));
    }

    #[test]
    fn a_site_on_a_stopped_connection_is_not_called_reachable() {
        let texts = Language::Tr.texts().site;
        let mut report = report("one.example", vec![to("192.0.2.1", Some("v"), true)]);
        report.stopped.insert("v".into());
        let view = site_view(&profile(), &report, texts);
        assert_eq!(view.title, "Açılmaz: VINN durduruldu");
        assert!(view.rows[0].1.starts_with("VINN (durduruldu)"), "{view:?}");
    }
}
