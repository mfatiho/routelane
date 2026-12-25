use crate::ui::shell::Section;
use crate::ui::{
    desktop_catalog::{application_display_name, DesktopCatalog},
    i18n::Texts,
    session::{OperationKind, OperationStage, SaveState, UiSession},
};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use routelane::domain::{HealthState, Profile, Rule, RuleAction, RuleSource};
use routelane::health::{DiagnosticCode, DiagnosticSubject};
use routelane::{
    backend::{FamilyExit, RuntimePhase, UncoveredReason},
    domain::{LaneId, PrimarySelection},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

pub fn health_label(health: HealthState, texts: Texts) -> &'static str {
    match health {
        HealthState::Healthy => texts.status_healthy,
        HealthState::Inactive => texts.inactive,
        HealthState::Applying => texts.ux.applying,
        HealthState::Degraded => texts.status_degraded,
        HealthState::Failed => texts.status_failed,
        HealthState::NeedsAuthorization => texts.authorization_denied,
    }
}

pub fn status_copy(session: &UiSession, texts: Texts) -> (&'static str, &'static str) {
    if let Some((kind, stage)) = session.operation() {
        return (
            if stage == OperationStage::Saving {
                texts.ux.saving
            } else {
                match kind {
                    OperationKind::Deactivate => texts.ux.closing,
                    OperationKind::Launch => texts.ux.starting,
                    OperationKind::Adopt => texts.ux.adopting,
                    OperationKind::Recover => texts.orphan_recovery_progress,
                    _ => texts.ux.applying,
                }
            },
            texts.ux.auth_possible,
        );
    }
    if !session.snapshot_known() {
        return (
            if session.last_error().is_some() {
                texts.ux.unknown
            } else {
                texts.ux.checking
            },
            texts.ux.last_known,
        );
    }
    let active = session
        .confirmed_status()
        .is_some_and(|s| s.applied_profile_id.is_some());
    let detail = match session.save_state() {
        SaveState::SavedUnapplied => texts.ux.saved_unapplied,
        SaveState::SavedInactive => texts.ux.saved_inactive,
        SaveState::Applied => texts.ux.applied,
        SaveState::Failed => texts.ux.config_failed,
        _ => {
            if active {
                texts.routing_active
            } else {
                texts.routing_inactive
            }
        }
    };
    (
        if active {
            texts.routing_active
        } else {
            texts.routing_inactive
        },
        detail,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AttentionAction {
    None,
    Warning,
    Reapply,
    Connections,
    /// The connection is stopped; the user may open it for this period.
    UseAnyway(LaneId),
}
struct AttentionItem {
    text: String,
    action: AttentionAction,
}
struct Attention {
    items: Vec<AttentionItem>,
    technical: Vec<String>,
}

/// The first two sites and how many more there are.
fn short_list(sites: &[String]) -> String {
    match sites {
        [first, second, rest @ ..] if !rest.is_empty() => {
            format!("{first}, {second} +{}", rest.len())
        }
        sites => sites.join(", "),
    }
}

fn attention_items(profile: &Profile, session: &UiSession, texts: Texts) -> Attention {
    let status = session
        .snapshot_known()
        .then(|| session.confirmed_status())
        .flatten();
    let mut result = Attention {
        items: vec![],
        technical: vec![],
    };
    if let Some(error) = session
        .last_error()
        .or_else(|| status.and_then(|s| s.last_error.as_ref()))
    {
        result.items.push(AttentionItem {
            text: if error.code == "UI_CONFIG_FAILED" {
                texts.ux.config_failed
            } else if error.code == "DAEMON_NEEDS_AUTHORIZATION" {
                texts.authorization_denied
            } else if error.code == "DAEMON_PREVIEW_STALE" {
                texts.ux.preview_stale
            } else {
                texts.ux.request_failed
            }
            .to_owned(),
            action: AttentionAction::None,
        });
        result.technical.push(error.to_string());
    }
    if let Some(status) = status {
        let active = status.applied_profile_id.as_ref() == Some(&profile.id);
        let saved_changes = active && session.needs_reapply(profile);
        for diagnostic in &status.health.diagnostics {
            let summary = match diagnostic.code {
                DiagnosticCode::DnsAnswersChanged => texts.ux.dns_changed,
                DiagnosticCode::DnsLookupFailed => texts.ux.dns_lookup_failed,
                DiagnosticCode::LaneInterfaceMissing => texts.ux.missing_interface,
                DiagnosticCode::LaneGatewayUnreachable => texts.ux.gateway_issue,
                DiagnosticCode::NftablesFeatureMissing => texts.ux.nft_issue,
                DiagnosticCode::PolicyApplyRolledBack => texts.ux.rolled_back,
                DiagnosticCode::RoutingResourceConflict => texts.ux.conflict,
            };
            let subject = match &diagnostic.subject {
                DiagnosticSubject::Lane(id) => profile
                    .lanes
                    .iter()
                    .find(|l| &l.id == id)
                    .map(|l| l.name.as_str())
                    .unwrap_or(id.as_str()),
                _ => texts.health_title,
            };
            let subject = match diagnostic.domains.as_slice() {
                [] => subject.to_owned(),
                domains => short_list(domains),
            };
            let mut text = format!("{subject}: {summary}");
            if diagnostic.code == DiagnosticCode::DnsAnswersChanged
                && !profile.routing.automatic_addresses
            {
                text = format!("{text} {}", texts.ux.dns_changed_automatic);
            }
            result.items.push(AttentionItem {
                text,
                action: match diagnostic.code {
                    DiagnosticCode::DnsAnswersChanged if active && !saved_changes => {
                        AttentionAction::Reapply
                    }
                    DiagnosticCode::DnsAnswersChanged | DiagnosticCode::DnsLookupFailed => {
                        AttentionAction::Warning
                    }
                    _ => AttentionAction::None,
                },
            });
            result.technical.push(format!(
                "{}\n{}\n{}",
                diagnostic.summary,
                diagnostic.technical_detail,
                diagnostic
                    .suggested_action
                    .as_ref()
                    .map(|a| a.description.as_str())
                    .unwrap_or("")
            ));
        }
        let mut leaking = BTreeMap::<UncoveredReason, Vec<String>>::new();
        for site in status
            .primary
            .rule_dns
            .iter()
            .flat_map(|dns| &dns.uncovered)
        {
            leaking
                .entry(site.reason)
                .or_default()
                .push(site.name.clone());
        }
        for (reason, sites) in leaking {
            let summary = match reason {
                UncoveredReason::NoResolver => texts.ux.name_no_resolver,
                UncoveredReason::ConnectionMissing => texts.ux.name_connection_missing,
                UncoveredReason::NoServer => texts.ux.name_no_server,
                UncoveredReason::ManagedElsewhere => texts.ux.name_managed_elsewhere,
                UncoveredReason::LocalName => texts.ux.name_local,
                UncoveredReason::TooMany => texts.ux.name_too_many,
                UncoveredReason::Failed => texts.ux.name_failed,
            };
            result.items.push(AttentionItem {
                text: format!("{}: {summary}", short_list(&sites)),
                action: AttentionAction::Warning,
            });
            result.technical.push(sites.join("\n"));
        }
        if status.primary.phase == RuntimePhase::NeedsReauthorization {
            result.items.push(AttentionItem {
                text: texts.primary.needs_reauthorization.to_owned(),
                action: AttentionAction::None,
            });
        }
        if saved_changes {
            result.items.push(AttentionItem {
                text: texts.ux.saved_unapplied.to_owned(),
                action: AttentionAction::Reapply,
            });
        }
    }
    let stopped = status
        .filter(|status| status.applied_profile_id.as_ref() == Some(&profile.id))
        .map(|status| status.primary.stopped.clone())
        .unwrap_or_default();
    for lane in &profile.lanes {
        if stopped.contains(&lane.id) {
            let text = texts.ux.quota_stopped.replace("{lane}", &lane.name);
            let quota = session
                .lane_usage(lane)
                .and_then(|usage| usage.quota.as_ref());
            result.items.push(match quota {
                Some(quota) => AttentionItem {
                    text: format!(
                        "{text} {}",
                        texts.ux.quota_stopped_until.replace(
                            "{date}",
                            &crate::ui::usage_widgets::reset_date(quota.next_reset, texts.language)
                        )
                    ),
                    action: AttentionAction::UseAnyway(lane.id.clone()),
                },
                None => AttentionItem {
                    text,
                    action: AttentionAction::Warning,
                },
            });
            continue;
        }
        let quota = session
            .lane_usage(lane)
            .and_then(|u| u.quota.as_ref())
            .filter(|q| q.settings.enabled);
        if let Some(quota) = quota.filter(|q| {
            u128::from(q.used_bytes) * 100
                >= u128::from(q.settings.limit_bytes) * u128::from(q.settings.warn_percent)
        }) {
            let percent = (u128::from(quota.used_bytes) * 100
                / u128::from(quota.settings.limit_bytes.max(1)))
            .min(u128::from(u64::MAX)) as u64;
            result.items.push(AttentionItem {
                text: texts
                    .ux
                    .quota_attention
                    .replace("{lane}", &lane.name)
                    .replace("{percent}", &percent.to_string())
                    .replace(
                        "{suffix}",
                        routelane::usage::notify::turkish_percent_suffix(match percent % 100 {
                            0 if percent > 0 => 100,
                            remainder => remainder as u8,
                        }),
                    ),
                action: AttentionAction::Connections,
            });
        }
    }
    result
}

pub(crate) struct TrafficRow {
    pub name: &'static str,
    pub title: String,
    pub subtitle: String,
}
pub(crate) fn traffic_rows(
    profile: &Profile,
    session: &UiSession,
    texts: Texts,
) -> Vec<TrafficRow> {
    let known = session.snapshot_known();
    let status = known.then(|| session.confirmed_status()).flatten();
    let overview = crate::ui::primary::primary_overview(profile, status);
    let lane_name = |id: &LaneId| {
        profile
            .lanes
            .iter()
            .find(|l| &l.id == id)
            .map_or_else(|| id.as_str().to_owned(), |l| l.name.clone())
    };
    let health = status
        .map(|s| health_label(s.health.state, texts))
        .unwrap_or(texts.ux.unknown);
    let health = if !known {
        session
            .confirmed_status()
            .map(|s| {
                format!(
                    "{health} · {}: {}",
                    texts.ux.last_known,
                    if s.applied_profile_id.is_some() {
                        texts.routing_active
                    } else {
                        texts.routing_inactive
                    }
                )
            })
            .unwrap_or_else(|| health.to_owned())
    } else {
        health.to_owned()
    };
    let mut rows = vec![TrafficRow {
        name: "overview-status",
        title: texts.ux.status.into(),
        subtitle: health,
    }];
    for (name, title, exit) in [
        (
            "overview-ipv4",
            texts.primary.effective_v4,
            overview.effective.as_ref().map(|(v4, _)| v4),
        ),
        (
            "overview-ipv6",
            texts.primary.effective_v6,
            overview.effective.as_ref().map(|(_, v6)| v6),
        ),
    ] {
        rows.push(TrafficRow {
            name,
            title: title.into(),
            subtitle: if !known {
                texts.ux.unknown.into()
            } else {
                match exit {
                    Some(FamilyExit::Lane(id)) => lane_name(id),
                    Some(FamilyExit::Blocked) => texts.primary.blocked.into(),
                    None => texts.primary.not_active.into(),
                }
            },
        });
    }
    rows.push(TrafficRow {
        name: "overview-preferred",
        title: texts.primary.preferred.into(),
        subtitle: match overview.preferred {
            PrimarySelection::Lane(id) => lane_name(&id),
            PrimarySelection::FollowSystemDefault => texts.primary.system_default.into(),
        },
    });
    if overview.backup_in_use {
        rows.push(TrafficRow {
            name: "overview-backup",
            title: texts.primary.backup_in_use.into(),
            subtitle: String::new(),
        });
    }
    let scope = crate::ui::primary::scope_overview(profile, status);
    let mode_name = |mode| match mode {
        routelane::domain::UnmatchedTraffic::PreserveSystem => texts.primary.scope_selective,
        routelane::domain::UnmatchedTraffic::UsePrimary => texts.primary.scope_use_primary,
    };
    rows.push(TrafficRow {
        name: "overview-saved-scope",
        title: texts.primary.saved_scope.into(),
        subtitle: mode_name(scope.saved).into(),
    });
    let detail = scope
        .applied
        .map(|mode| crate::ui::window::scope_line(mode, texts.primary))
        .unwrap_or("");
    rows.push(TrafficRow {
        name: "overview-applied-scope",
        title: format!(
            "{}: {}",
            texts.primary.applied_scope,
            if !known {
                texts.ux.unknown
            } else {
                scope
                    .applied
                    .map_or(texts.primary.scope_not_applied, mode_name)
            }
        ),
        subtitle: if scope.differs() {
            format!("{detail}\n{}", texts.ux.saved_unapplied)
        } else {
            detail.into()
        },
    });
    rows
}

/// The visual tone of a status row. Colour is never the only signal: every
/// tone also has its own icon and the row text names the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Warning,
    Error,
    Inactive,
    Unknown,
}

impl Tone {
    fn icon(self) -> &'static str {
        match self {
            Self::Good => "emblem-ok-symbolic",
            Self::Warning => "dialog-warning-symbolic",
            Self::Error => "dialog-error-symbolic",
            Self::Inactive => "system-shutdown-symbolic",
            Self::Unknown => "dialog-question-symbolic",
        }
    }
    fn style_class(self) -> Option<&'static str> {
        match self {
            Self::Good => Some("success"),
            Self::Warning => Some("warning"),
            Self::Error => Some("error"),
            Self::Inactive | Self::Unknown => None,
        }
    }
}

fn health_tone(health: HealthState) -> Tone {
    match health {
        HealthState::Healthy => Tone::Good,
        HealthState::Inactive => Tone::Inactive,
        HealthState::Applying => Tone::Unknown,
        HealthState::Degraded | HealthState::NeedsAuthorization => Tone::Warning,
        HealthState::Failed => Tone::Error,
    }
}

/// Only a known snapshot may claim a state; otherwise the tone is unknown.
pub(crate) fn routing_tone(session: &UiSession) -> Tone {
    match session
        .snapshot_known()
        .then(|| session.confirmed_status())
        .flatten()
    {
        None => Tone::Unknown,
        Some(status) if status.applied_profile_id.is_none() => Tone::Inactive,
        Some(status) => health_tone(status.health.state),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConnectionRow {
    pub name: String,
    pub title: String,
    pub interface: String,
    pub subtitle: String,
    /// Enabled applications and rules saved for this connection.
    pub assigned: Option<String>,
    pub tone: Tone,
    /// Fraction of an enabled quota used this period, at most 1.
    pub quota: Option<f64>,
    /// The enabled quota itself, drawn with the app's shared quota bar.
    pub quota_status: Option<routelane::usage::service::QuotaStatus>,
}

/// One summary row per connection: verified health and current use only from
/// a known snapshot, saved roles always, and an enabled quota when reported.
pub(crate) fn connection_rows(
    profile: &Profile,
    session: &UiSession,
    texts: Texts,
    catalog: &DesktopCatalog,
) -> Vec<ConnectionRow> {
    let status = session
        .snapshot_known()
        .then(|| session.confirmed_status())
        .flatten();
    let effective = crate::ui::primary::primary_overview(profile, status).effective;
    // With routing off there is nothing to verify, so nothing is missing.
    let off = status.is_some_and(|status| status.applied_profile_id.is_none());
    profile
        .lanes
        .iter()
        .map(|lane| {
            let health = status.and_then(|s| s.health.lanes.get(&lane.id).copied());
            let mut parts = vec![lane.interface.as_str().to_owned()];
            match health {
                // The routing row above already says that internet access is
                // not tested; one connection needs only its own result.
                Some(HealthState::Healthy) => parts.push(texts.dashboard.lane_verified.to_owned()),
                Some(health) if !off => parts.push(health_label(health, texts).to_owned()),
                None if !off => parts.push(texts.ux.unknown.to_owned()),
                _ => {}
            }
            if profile.routing.primary == PrimarySelection::Lane(lane.id.clone()) {
                parts.push(texts.dashboard.role_primary.to_owned());
            }
            if profile.routing.backups.contains(&lane.id) {
                parts.push(texts.dashboard.role_backup.to_owned());
            }
            let exit = FamilyExit::Lane(lane.id.clone());
            if effective
                .as_ref()
                .is_some_and(|(v4, v6)| *v4 == exit || *v6 == exit)
            {
                parts.push(texts.dashboard.role_in_use.to_owned());
            }
            let enabled_quota = session
                .lane_usage(lane)
                .and_then(|usage| usage.quota.as_ref())
                .filter(|quota| quota.settings.enabled);
            let quota = enabled_quota.map(|quota| {
                (quota.used_bytes as f64 / quota.settings.limit_bytes.max(1) as f64).min(1.0)
            });
            if let Some(fraction) = quota {
                parts.push(
                    texts
                        .usage
                        .quota_badge
                        .replace("{percent}", &format!("{:.0}", fraction * 100.0)),
                );
            }
            ConnectionRow {
                name: format!("overview-lane-{}", lane.id.as_str()),
                title: lane.name.clone(),
                interface: lane.interface.as_str().to_owned(),
                subtitle: parts.join(" · "),
                assigned: assigned_names(profile, &lane.id, texts, catalog),
                tone: if off {
                    Tone::Inactive
                } else {
                    health.map_or(Tone::Unknown, health_tone)
                },
                quota,
                quota_status: enabled_quota.cloned(),
            }
        })
        .collect()
}

/// "Assigned: Firefox, example.com +2" for the enabled rules of one lane, in
/// the order they are saved.
fn assigned_names(
    profile: &Profile,
    lane: &LaneId,
    texts: Texts,
    catalog: &DesktopCatalog,
) -> Option<String> {
    const SHOWN: usize = 3;
    let mut rules = profile
        .rules
        .iter()
        .filter(|rule| rule.enabled && rule.action == RuleAction::Route(lane.clone()))
        .collect::<Vec<_>>();
    // Applications first: they decide before destination routes.
    rules.sort_by(|a, b| {
        let target = |rule: &Rule| !matches!(rule.source, RuleSource::Application(_));
        target(a).cmp(&target(b)).then_with(|| a.execution_cmp(b))
    });
    let names = rules
        .iter()
        .take(SHOWN)
        .map(|rule| match &rule.source {
            RuleSource::Application(selector) => application_display_name(selector, catalog),
            RuleSource::Any => crate::ui::rule_editor::target_text(&rule.target),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let more = match rules.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" +{more}"),
    };
    (!rules.is_empty()).then(|| {
        texts
            .ux
            .assigned
            .replace("{names}", &format!("{names}{more}"))
    })
}

type UseAnyway = Rc<RefCell<Rc<dyn Fn(&LaneId)>>>;
type SelectSection = Rc<RefCell<Rc<dyn Fn(Section)>>>;

#[derive(Clone)]
pub struct Overview {
    pub root: gtk::Box,
    pub reapply: gtk::Button,
    pub refresh: gtk::Button,
    attention: adw::PreferencesGroup,
    system_attention: adw::ActionRow,
    notices: gtk::ListBox,
    quotas: gtk::ListBox,
    reapply_row: adw::ActionRow,
    routing: gtk::ListBox,
    connections_group: adw::PreferencesGroup,
    connections: gtk::ListBox,
    details_expanded: Rc<Cell<bool>>,
    technical: gtk::Label,
    expander: gtk::Expander,
    on_select: SelectSection,
    on_use_anyway: UseAnyway,
    rendered: RefCell<String>,
    catalog: RefCell<DesktopCatalog>,
    texts: Texts,
}

fn list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list
}
fn clear(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}
fn row(title: &str, subtitle: &str, name: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&glib::markup_escape_text(title))
        .subtitle(&glib::markup_escape_text(subtitle))
        .build();
    row.set_title_lines(0);
    row.set_subtitle_lines(0);
    row.set_widget_name(name);
    row
}
/// A status icon at the start of a row; the row text always names the state.
fn tone_icon(tone: Tone) -> gtk::Image {
    let icon = gtk::Image::from_icon_name(tone.icon());
    if let Some(class) = tone.style_class() {
        icon.add_css_class(class);
    } else {
        icon.add_css_class("dim-label");
    }
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    icon
}
/// An icon that only says what a row is about.
fn plain_icon(name: &str) -> gtk::Image {
    let icon = gtk::Image::from_icon_name(name);
    icon.add_css_class("dim-label");
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    icon
}
fn navigate(row: &adw::ActionRow, on_select: &SelectSection, section: Section) {
    row.set_activatable(true);
    let chevron = gtk::Image::from_icon_name("go-next-symbolic");
    chevron.add_css_class("dim-label");
    chevron.set_accessible_role(gtk::AccessibleRole::Presentation);
    row.add_suffix(&chevron);
    let on_select = on_select.clone();
    row.connect_activated(move |_| {
        let select = on_select.borrow().clone();
        select(section);
    });
}

impl Overview {
    pub fn new(texts: Texts) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
        content.set_margin_top(12);
        content.set_margin_bottom(24);
        content.set_margin_start(12);
        content.set_margin_end(12);
        // Readable line length on wide windows, full width on narrow ones.
        root.append(&crate::ui::style::content_clamp(&content));
        let group = |title: &str, name: &str| {
            let group = adw::PreferencesGroup::builder().title(title).build();
            group.set_widget_name(name);
            content.append(&group);
            group
        };
        let on_select: SelectSection = Rc::new(RefCell::new(Rc::new(|_| {})));

        // 1. Needs attention: first, but only when something needs the user.
        let attention = group(texts.ux.attention, "overview-attention");
        attention.set_visible(false);
        let notices = list();
        attention.add(&notices);
        let system_attention = row(texts.system_primary.title, "", "overview-system-primary");
        system_attention.set_visible(false);
        system_attention.add_prefix(&tone_icon(Tone::Warning));
        navigate(&system_attention, &on_select, Section::Connections);
        notices.append(&system_attention);
        let reapply = gtk::Button::with_label(texts.ux.reapply);
        reapply.set_widget_name("overview-reapply");
        reapply.set_valign(gtk::Align::Center);
        reapply.add_css_class("suggested-action");
        crate::ui::form::wrap_button(&reapply);
        let reapply_row = row(texts.ux.saved_unapplied, "", "overview-saved-unapplied");
        reapply_row.add_prefix(&tone_icon(Tone::Warning));
        reapply_row.add_suffix(&reapply);
        reapply_row.set_visible(false);
        notices.append(&reapply_row);
        let quotas = list();
        attention.add(&quotas);
        let technical = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .selectable(true)
            .build();
        let technical_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        technical_box.append(&technical);
        let copy = gtk::Button::with_label(texts.copy_error);
        copy.set_halign(gtk::Align::Start);
        let details = technical.clone();
        copy.connect_clicked(move |_| details.clipboard().set_text(&details.text()));
        technical_box.append(&copy);
        let expander = gtk::Expander::builder()
            .label(texts.technical_details)
            .child(&technical_box)
            .margin_top(6)
            .build();
        expander.set_widget_name("overview-technical");
        attention.add(&expander);

        // 2. Routing: verified state first, family exits, applied scope;
        //    saved preferences and evidence notes behind "details".
        let traffic_group = group(texts.dashboard.routing_group, "overview-traffic");
        let routing = list();
        traffic_group.add(&routing);

        // 3. Connections: one row each; details live on the Connections tab.
        let connections_group = group(texts.ux.connections, "overview-connections");
        let connections = list();
        connections_group.add(&connections);

        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.set_widget_name("overview-footer");
        let refresh = gtk::Button::with_label(texts.ux.refresh);
        refresh.set_widget_name("overview-refresh");
        let help = gtk::Button::with_label(texts.ux.help);
        help.set_widget_name("overview-help");
        // Secondary to everything above; F5 refreshes too.
        refresh.add_css_class("flat");
        help.add_css_class("flat");
        footer.append(&refresh);
        footer.append(&help);
        content.append(&footer);
        let help_text = gtk::Label::builder()
            .label(texts.ux.snapshot_help)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .visible(false)
            .build();
        help_text.set_widget_name("overview-help-text");
        help_text.add_css_class("dim-label");
        content.append(&help_text);
        help.connect_clicked(move |_| help_text.set_visible(!help_text.is_visible()));
        Self {
            root,
            reapply,
            refresh,
            attention,
            system_attention,
            notices,
            quotas,
            reapply_row,
            routing,
            connections_group,
            connections,
            details_expanded: Rc::new(Cell::new(false)),
            technical,
            expander,
            on_select,
            on_use_anyway: Rc::new(RefCell::new(Rc::new(|_| {}))),
            rendered: RefCell::new(String::new()),
            catalog: RefCell::new(DesktopCatalog::default()),
            texts,
        }
    }
    /// Gives applications their display names on the next update.
    pub fn set_catalog(&self, catalog: DesktopCatalog) {
        *self.catalog.borrow_mut() = catalog;
    }
    pub fn set_on_select(&self, on_select: Rc<dyn Fn(Section)>) {
        *self.on_select.borrow_mut() = on_select;
    }
    pub fn set_on_use_anyway(&self, on_use_anyway: Rc<dyn Fn(&LaneId)>) {
        *self.on_use_anyway.borrow_mut() = on_use_anyway;
    }
    pub fn set_system_attention(&self, message: Option<&str>) {
        self.system_attention.set_visible(message.is_some());
        self.system_attention
            .set_subtitle(&glib::markup_escape_text(message.unwrap_or("")));
    }
    pub fn update(&self, profile: &Profile, session: &UiSession) {
        let texts = self.texts;
        let attention = attention_items(profile, session, texts);
        let traffic: Vec<(String, String, &'static str)> = traffic_rows(profile, session, texts)
            .into_iter()
            .map(|row| (row.title, row.subtitle, row.name))
            .collect();
        let tone = routing_tone(session);
        let lanes = connection_rows(profile, session, texts, &self.catalog.borrow());
        let items: Vec<(String, AttentionAction)> = attention
            .items
            .iter()
            .map(|item| (item.text.clone(), item.action.clone()))
            .collect();
        // Rows are rebuilt only when their content changes: a usage or status
        // poll must not reset keyboard focus on an activatable row.
        let key = format!(
            "{items:?}{:?}{traffic:?}{tone:?}{lanes:?}",
            attention.technical
        );
        if *self.rendered.borrow() != key {
            *self.rendered.borrow_mut() = key;
            self.render_attention(&items, &attention.technical);
            self.render_routing(&traffic, tone);
            self.render_connections(&lanes, profile.lanes.is_empty());
        }
        self.reapply
            .set_sensitive(session.config_writable() && !session.is_busy());
        self.refresh.set_sensitive(!session.is_busy());
        self.attention
            .set_visible(!attention.items.is_empty() || self.system_attention.get_visible());
        let mut child = self.notices.first_child();
        let mut any_visible = false;
        while let Some(widget) = child {
            any_visible |= widget.get_visible();
            child = widget.next_sibling();
        }
        self.notices.set_visible(any_visible);
    }

    fn render_attention(&self, items: &[(String, AttentionAction)], technical: &[String]) {
        // The system-exit and reapply rows are permanent; only notices change.
        let mut child = self.notices.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.widget_name() == "overview-notice" {
                self.notices.remove(&widget);
            }
        }
        clear(&self.quotas);
        let mut reapply = false;
        for (text, action) in items {
            match action {
                AttentionAction::Reapply => {
                    self.reapply_row.set_title(&glib::markup_escape_text(text));
                    reapply = true;
                }
                AttentionAction::Connections => {
                    let row = row(text, "", "overview-notice");
                    row.add_prefix(&tone_icon(Tone::Warning));
                    navigate(&row, &self.on_select, Section::Connections);
                    self.quotas.append(&row);
                }
                AttentionAction::UseAnyway(lane_id) => {
                    let row = row(text, "", "overview-notice");
                    row.add_prefix(&tone_icon(Tone::Warning));
                    let button = gtk::Button::with_label(self.texts.ux.quota_use_anyway);
                    button.set_widget_name("overview-use-anyway");
                    button.set_valign(gtk::Align::Center);
                    crate::ui::form::wrap_button(&button);
                    let handler = self.on_use_anyway.clone();
                    let lane_id = lane_id.clone();
                    button.connect_clicked(move |_| {
                        let handler = handler.borrow().clone();
                        handler(&lane_id);
                    });
                    row.add_suffix(&button);
                    self.quotas.append(&row);
                }
                AttentionAction::None | AttentionAction::Warning => {
                    let row = row(text, "", "overview-notice");
                    row.add_prefix(&tone_icon(if *action == AttentionAction::Warning {
                        Tone::Warning
                    } else {
                        Tone::Error
                    }));
                    self.notices.append(&row);
                }
            }
        }
        self.reapply_row.set_visible(reapply);
        self.reapply.set_visible(reapply);
        self.quotas.set_visible(self.quotas.first_child().is_some());
        self.technical.set_label(&technical.join("\n\n"));
        self.expander.set_visible(!technical.is_empty());
    }

    fn render_routing(&self, traffic: &[(String, String, &'static str)], tone: Tone) {
        // While routing is off or unverified the exits all say the same thing;
        // keep them one click away instead of repeating it on four rows.
        let active = !matches!(tone, Tone::Inactive | Tone::Unknown);
        clear(&self.routing);
        let details = adw::ExpanderRow::builder()
            .title(self.texts.dashboard.routing_details)
            .subtitle(self.texts.primary.local_evidence)
            .expanded(self.details_expanded.get())
            .build();
        details.set_widget_name("overview-routing-details");
        let remembered = self.details_expanded.clone();
        details.connect_expanded_notify(move |row| remembered.set(row.is_expanded()));
        for (title, subtitle, name) in traffic {
            let item = row(title, subtitle, name);
            match *name {
                "overview-status" => {
                    item.add_prefix(&tone_icon(tone));
                    self.routing.append(&item);
                }
                "overview-backup" => {
                    item.add_prefix(&tone_icon(Tone::Warning));
                    self.routing.append(&item);
                }
                // An icon on every row keeps their texts on one line.
                "overview-ipv4" | "overview-ipv6" if active => {
                    item.add_prefix(&plain_icon("network-transmit-receive-symbolic"));
                    self.routing.append(&item);
                }
                "overview-applied-scope" if active => {
                    item.add_prefix(&plain_icon("view-list-symbolic"));
                    self.routing.append(&item);
                }
                _ => details.add_row(&item),
            }
        }
        details.add_prefix(&plain_icon("document-properties-symbolic"));
        self.routing.append(&details);
    }

    fn render_connections(&self, lanes: &[ConnectionRow], empty: bool) {
        clear(&self.connections);
        self.connections_group.set_visible(!empty);
        for lane in lanes {
            let subtitle = match &lane.assigned {
                Some(assigned) => format!("{}\n{assigned}", lane.subtitle),
                None => lane.subtitle.clone(),
            };
            let item = row(&lane.title, &subtitle, &lane.name);
            let icon = tone_icon(lane.tone);
            if lane.tone == Tone::Inactive {
                // The routing row shows that everything is off.
                icon.set_icon_name(Some(crate::ui::connections::interface_icon(
                    &lane.interface,
                )));
            }
            item.add_prefix(&icon);
            if let Some(quota) = &lane.quota_status {
                let bar = crate::ui::charts::QuotaBar::new(quota, self.texts.language).area;
                bar.set_hexpand(false);
                bar.set_valign(gtk::Align::Center);
                bar.set_widget_name(&format!("{}-quota", lane.name));
                item.add_suffix(&bar);
            }
            navigate(&item, &self.on_select, Section::Connections);
            self.connections.append(&item);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{models::DaemonToUi, ui::i18n::LanguageTexts};
    use routelane::domain::{Lane, LaneFailurePolicy};
    use routelane::{
        backend::{FamilyPair, PrimaryDecision, RuntimeGrant, RuntimeStatus},
        config::Language,
        domain::UnmatchedTraffic,
        health::HealthReport,
        ipc::{ApplyProfileResult, DaemonRequest, DaemonResponse, DaemonResult, DaemonStatus},
        usage::{
            quota::LaneQuota,
            service::{LaneUsage, QuotaStatus, UsageReport},
            LocalDate, UsageTotals,
        },
    };

    fn profile() -> Profile {
        Profile {
            id: "work".into(),
            name: "Work".into(),
            enabled: true,
            routing: routelane::domain::RoutingPolicy {
                primary: PrimarySelection::Lane("ethernet".into()),
                backups: vec!["vinn".into()],
                ..Default::default()
            },
            lanes: [("ethernet", "Ethernet"), ("vinn", "VINN")]
                .into_iter()
                .map(|(id, name)| Lane {
                    id: id.into(),
                    name: name.into(),
                    interface: id.into(),
                    fallback_lane: None,
                    failure_policy: LaneFailurePolicy::Block,
                })
                .collect(),
            rules: vec![],
        }
    }
    fn sent(effects: Vec<crate::ui::session::UiEffect>) -> String {
        effects
            .into_iter()
            .find_map(|effect| match effect {
                crate::ui::session::UiEffect::Send(request) => Some(request.request_id),
                _ => None,
            })
            .expect("a request")
    }
    /// Establishes a locally confirmed apply, including independent family exits and scope.
    pub(crate) fn applied_session(profile: &Profile) -> UiSession {
        let mut session = UiSession::new(profile.clone(), true);
        session.handle_daemon(DaemonToUi::ConnectionEstablished { epoch: 1 });
        let mut status = DaemonStatus {
            generation: 0,
            event_sequence: 0,
            health: HealthReport::inactive(),
            desired_profile_id: None,
            applied_profile_id: None,
            last_error: None,
            primary: RuntimeStatus::default(),
        };
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status: status.clone(),
            profiles: vec![profile.clone()],
        });
        let id = sent(
            session
                .begin_request(
                    DaemonRequest::ApplyProfile(profile.clone()),
                    Some(profile.clone()),
                )
                .unwrap(),
        );
        let hash = routelane::backend::policy_hash(
            profile,
            &routelane::backend::ResolutionSnapshot::empty(),
        );
        session.handle_daemon(DaemonToUi::Response {
            epoch: 1,
            response: DaemonResponse::success(
                id,
                DaemonResult::Applied(ApplyProfileResult {
                    generation: 1,
                    plan_hash: hash,
                }),
            ),
        });
        status.generation = 1;
        status.event_sequence = 1;
        status.desired_profile_id = Some(profile.id.clone());
        status.applied_profile_id = Some(profile.id.clone());
        status.health = HealthReport::from_parts(
            HealthState::Healthy,
            profile
                .lanes
                .iter()
                .map(|l| (l.id.clone(), HealthState::Healthy))
                .collect(),
            vec![],
        );
        status.primary = RuntimeStatus {
            grant: Some(RuntimeGrant {
                owner_uid: 1000,
                boot_id: "boot".into(),
                network_namespace: 1,
                policy_hash: hash,
                interfaces: Default::default(),
            }),
            generation: 1,
            phase: RuntimePhase::Armed,
            unmatched_traffic: Some(profile.routing.unmatched_traffic),
            decision: Some(PrimaryDecision {
                preferred: FamilyPair {
                    v4: profile.lanes.first().map(|l| l.id.clone()),
                    v6: None,
                },
                effective: FamilyPair {
                    v4: profile
                        .lanes
                        .first()
                        .map_or(FamilyExit::Blocked, |l| FamilyExit::Lane(l.id.clone())),
                    v6: FamilyExit::Blocked,
                },
            }),
            ..RuntimeStatus::default()
        };
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![profile.clone()],
        });
        assert!(!session.needs_reapply(profile));
        session
    }
    #[test]
    fn dns_reapply_only_for_changed_answers_on_the_selected_active_profile() {
        let profile = profile();
        let mut session = applied_session(&profile);
        for code in [
            DiagnosticCode::DnsAnswersChanged,
            DiagnosticCode::DnsLookupFailed,
        ] {
            let mut status = session.confirmed_status().unwrap().clone();
            status.event_sequence += 1;
            status.health = HealthReport::failure(
                HealthState::Degraded,
                code,
                DiagnosticSubject::Policy,
                "DNS",
                "lookup",
                None,
            );
            session.handle_daemon(DaemonToUi::Snapshot {
                epoch: 1,
                status,
                profiles: vec![profile.clone()],
            });
            for texts in [Language::Tr.texts(), Language::En.texts()] {
                let attention = attention_items(&profile, &session, texts);
                assert_eq!(attention.items.len(), 1);
                let item = &attention.items[0];
                assert_eq!(
                    item.action == AttentionAction::Reapply,
                    code == DiagnosticCode::DnsAnswersChanged
                );
                assert!(item.text.contains("DNS"));
                assert_ne!(item.text, texts.ux.saved_unapplied);
                let mut other = profile.clone();
                other.id = "other".into();
                assert!(!attention_items(&other, &session, texts)
                    .items
                    .iter()
                    .any(|item| item.action == AttentionAction::Reapply));
            }
        }
    }

    #[test]
    fn dns_attention_names_the_affected_domains() {
        let profile = profile();
        let mut session = applied_session(&profile);
        for (domains, expected) in [
            (vec!["one.example"], "one.example: "),
            (
                vec!["one.example", "two.example"],
                "one.example, two.example: ",
            ),
            (
                vec![
                    "one.example",
                    "two.example",
                    "three.example",
                    "four.example",
                ],
                "one.example, two.example +2: ",
            ),
        ] {
            let mut status = session.confirmed_status().unwrap().clone();
            status.event_sequence += 1;
            status.health = HealthReport::failure(
                HealthState::Healthy,
                DiagnosticCode::DnsAnswersChanged,
                DiagnosticSubject::Policy,
                "DNS",
                "lookup",
                None,
            );
            status.health.diagnostics[0].domains = domains.into_iter().map(Into::into).collect();
            session.handle_daemon(DaemonToUi::Snapshot {
                epoch: 1,
                status,
                profiles: vec![profile.clone()],
            });
            for texts in [Language::Tr.texts(), Language::En.texts()] {
                let attention = attention_items(&profile, &session, texts);
                assert_eq!(attention.items.len(), 1);
                assert_eq!(
                    attention.items[0].text,
                    format!(
                        "{expected}{} {}",
                        texts.ux.dns_changed, texts.ux.dns_changed_automatic
                    )
                );
                // Once chosen, the setting is not advertised any more.
                let mut automatic = profile.clone();
                automatic.routing.automatic_addresses = true;
                let attention = attention_items(&automatic, &session, texts);
                assert!(attention
                    .items
                    .iter()
                    .any(|item| item.text == format!("{expected}{}", texts.ux.dns_changed)));
            }
        }
    }

    #[test]
    fn a_site_whose_name_can_leak_is_named_with_the_reason() {
        use routelane::backend::{RuleDnsStatus, UncoveredReason, UncoveredSite};
        let profile = profile();
        let mut session = applied_session(&profile);
        let site = |name: &str, reason| UncoveredSite {
            name: name.into(),
            reason,
        };
        let mut shown = |uncovered: Vec<UncoveredSite>| {
            let mut status = session.confirmed_status().unwrap().clone();
            status.event_sequence += 1;
            status.primary.rule_dns = Some(RuleDnsStatus { uncovered });
            session.handle_daemon(DaemonToUi::Snapshot {
                epoch: 1,
                status,
                profiles: vec![profile.clone()],
            });
            attention_items(&profile, &session, Language::Tr.texts())
                .items
                .into_iter()
                .map(|item| (item.text, item.action == AttentionAction::Warning))
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(vec![]), vec![]);
        let texts = Language::Tr.texts().ux;
        assert_eq!(
            shown(vec![
                site("one.example", UncoveredReason::ConnectionMissing),
                site("wiki.corp.example", UncoveredReason::LocalName),
                site("two.example", UncoveredReason::ConnectionMissing),
                site("three.example", UncoveredReason::ConnectionMissing),
            ]),
            [
                (
                    format!(
                        "one.example, two.example +1: {}",
                        texts.name_connection_missing
                    ),
                    true
                ),
                (format!("wiki.corp.example: {}", texts.name_local), true),
            ]
        );
    }

    #[test]
    fn stale_preview_prompts_review_instead_of_generic_failure() {
        let profile = profile();
        let mut session = applied_session(&profile);
        let mut status = session.confirmed_status().unwrap().clone();
        status.event_sequence += 1;
        status.last_error = Some(routelane::ipc::IpcError::new(
            "DAEMON_PREVIEW_STALE",
            "stale",
        ));
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![profile.clone()],
        });
        for texts in [Language::Tr.texts(), Language::En.texts()] {
            let attention = attention_items(&profile, &session, texts);
            assert_ne!(attention.items[0].text, texts.ux.request_failed);
            assert_ne!(attention.items[0].action, AttentionAction::Reapply);
        }
    }

    #[test]
    fn healthy_applied_profile_has_no_attention_but_saved_changes_need_reapply() {
        let mut profile = profile();
        let session = applied_session(&profile);
        assert!(attention_items(&profile, &session, Language::En.texts())
            .items
            .is_empty());
        profile.routing.unmatched_traffic = UnmatchedTraffic::UsePrimary;
        let attention = attention_items(&profile, &session, Language::En.texts());
        assert_eq!(attention.items.len(), 1);
        assert_eq!(attention.items[0].action, AttentionAction::Reapply);
    }
    #[test]
    fn traffic_keeps_family_exits_and_saved_applied_scopes_separate() {
        let mut profile = profile();
        let session = applied_session(&profile);
        profile.routing.unmatched_traffic = UnmatchedTraffic::UsePrimary;
        let texts = Language::En.texts();
        let rows = traffic_rows(&profile, &session, texts);
        assert_eq!(
            rows.iter()
                .find(|r| r.name == "overview-ipv4")
                .unwrap()
                .subtitle,
            "Ethernet"
        );
        assert_eq!(
            rows.iter()
                .find(|r| r.name == "overview-ipv6")
                .unwrap()
                .subtitle,
            texts.primary.blocked
        );
        assert_eq!(
            rows.iter()
                .find(|r| r.name == "overview-saved-scope")
                .unwrap()
                .subtitle,
            texts.primary.scope_use_primary
        );
        let applied = rows
            .iter()
            .find(|r| r.name == "overview-applied-scope")
            .unwrap();
        assert!(applied.title.contains(texts.primary.scope_selective));
        assert!(applied.subtitle.contains(crate::ui::window::scope_line(
            UnmatchedTraffic::PreserveSystem,
            texts.primary
        )));
        assert!(applied.subtitle.contains(texts.ux.saved_unapplied));
    }
    #[test]
    fn unknown_snapshot_hides_effective_exits_roles_and_health_diagnostics() {
        let profile = profile();
        let mut session = applied_session(&profile);
        let texts = Language::En.texts();
        let mut status = session.confirmed_status().unwrap().clone();
        status.event_sequence += 1;
        status.health = HealthReport::failure(
            HealthState::Degraded,
            DiagnosticCode::LaneInterfaceMissing,
            DiagnosticSubject::Lane("vinn".into()),
            "missing interface",
            "usb0 missing",
            None,
        );
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![profile.clone()],
        });
        let attention = attention_items(&profile, &session, texts);
        assert_eq!(
            attention.items[0].text,
            format!("VINN: {}", texts.ux.missing_interface)
        );
        assert!(attention.technical[0].contains("usb0 missing"));
        session.handle_daemon(DaemonToUi::DaemonUnavailable {
            epoch: 1,
            request_id: None,
            error: routelane::ipc::IpcError::new("OFFLINE", "offline"),
        });
        let texts = Language::En.texts();
        let rows = traffic_rows(&profile, &session, texts);
        assert!(rows
            .iter()
            .find(|r| r.name == "overview-status")
            .unwrap()
            .subtitle
            .contains(texts.ux.last_known));
        for name in ["overview-ipv4", "overview-ipv6"] {
            assert_eq!(
                rows.iter().find(|r| r.name == name).unwrap().subtitle,
                texts.ux.unknown
            );
        }
        let attention = attention_items(&profile, &session, texts);
        assert_eq!(attention.items.len(), 1);
        assert_eq!(attention.items[0].text, texts.ux.request_failed);
        assert_eq!(attention.technical, ["OFFLINE: offline"]);
        assert!(!attention
            .items
            .iter()
            .any(|item| item.action == AttentionAction::Reapply));
    }
    #[test]
    fn reauthorization_attention_requires_a_known_snapshot() {
        let profile = profile();
        let mut session = applied_session(&profile);
        let mut status = session.confirmed_status().unwrap().clone();
        status.event_sequence += 1;
        status.primary.phase = RuntimePhase::NeedsReauthorization;
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![profile.clone()],
        });
        let texts = Language::Tr.texts();
        assert!(attention_items(&profile, &session, texts)
            .items
            .iter()
            .any(|item| item.text == texts.primary.needs_reauthorization));
    }
    #[test]
    fn a_stopped_connection_replaces_its_quota_notice_and_can_be_opened() {
        let profile = profile();
        let mut session = applied_session(&profile);
        let mut status = session.confirmed_status().unwrap().clone();
        status.primary.stopped.insert("vinn".into());
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![profile.clone()],
        });
        let shown = |profile: &Profile, session: &UiSession, texts| {
            attention_items(profile, session, texts)
                .items
                .into_iter()
                .map(|item| (item.text, item.action))
                .collect::<Vec<_>>()
        };
        let tr = Language::Tr.texts();
        let name = &profile.lanes[1].name;
        let stopped = tr.ux.quota_stopped.replace("{lane}", name);
        // Without a verified quota there is nothing to send back.
        assert_eq!(
            shown(&profile, &session, tr),
            [(stopped.clone(), AttentionAction::Warning)]
        );
        with_vinn_quota(&mut session, 96, true);
        assert_eq!(
            shown(&profile, &session, tr),
            [(
                format!("{stopped} 1 Aralık'ta kendiliğinden açılır."),
                AttentionAction::UseAnyway("vinn".into())
            )]
        );
        // A profile that is not the active one says nothing about it.
        let mut other = profile.clone();
        other.id = "other".into();
        assert!(shown(&other, &session, tr)
            .iter()
            .all(|(_, action)| *action == AttentionAction::Connections));
    }
    fn with_vinn_quota(session: &mut UiSession, used_bytes: u64, enabled: bool) {
        let id = sent(
            session
                .begin_request(DaemonRequest::GetUsage { fast_lane: None }, None)
                .unwrap(),
        );
        session.handle_daemon(DaemonToUi::Response {
            epoch: 1,
            response: DaemonResponse::success(
                id,
                DaemonResult::Usage(UsageReport {
                    lanes: vec![LaneUsage {
                        lane_id: "vinn".into(),
                        interface: "vinn".into(),
                        available: true,
                        today: UsageTotals::default(),
                        daily: vec![],
                        rate: None,
                        recent_rates: vec![],
                        quota: Some(QuotaStatus {
                            settings: LaneQuota {
                                enabled,
                                limit_bytes: 100,
                                reset_day: 1,
                                warn_percent: 80,
                                stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                                use_anyway: None,
                            },
                            period_start: LocalDate::parse("2026-11-01").unwrap(),
                            next_reset: LocalDate::parse("2026-12-01").unwrap(),
                            used_bytes,
                            measured: UsageTotals::default(),
                        }),
                    }],
                }),
            ),
        });
    }

    #[test]
    fn quota_rows_and_attention_require_current_interface_and_verified_report() {
        let mut profile = profile();
        let mut session = applied_session(&profile);
        let texts = Language::En.texts();
        let no_quota = |profile: &Profile, session: &UiSession| {
            assert!(
                connection_rows(profile, session, texts, &Default::default())[1]
                    .quota_status
                    .is_none()
            );
            assert!(!attention_items(profile, session, texts)
                .items
                .iter()
                .any(|item| item.action == AttentionAction::Connections));
        };
        with_vinn_quota(&mut session, 80, true);
        profile.lanes[1].interface = "new0".into();
        no_quota(&profile, &session);
        profile.lanes[1].interface = "vinn".into();
        let poll = sent(
            session
                .begin_request(DaemonRequest::GetUsage { fast_lane: None }, None)
                .unwrap(),
        );
        session.handle_daemon(DaemonToUi::DaemonUnavailable {
            epoch: 1,
            request_id: Some(poll),
            error: routelane::ipc::IpcError::new("IPC_TIMEOUT", "timeout"),
        });
        no_quota(&profile, &session);
        with_vinn_quota(&mut session, 80, true);
        assert_eq!(
            connection_rows(&profile, &session, texts, &Default::default())[1].quota,
            Some(0.8)
        );
        session.handle_daemon(DaemonToUi::DaemonUnavailable {
            epoch: 1,
            request_id: None,
            error: routelane::ipc::IpcError::new("IPC_TIMEOUT", "timeout"),
        });
        no_quota(&profile, &session);
    }

    #[test]
    fn connection_rows_show_verified_health_roles_and_enabled_quota() {
        let profile = profile();
        let mut session = applied_session(&profile);
        for language in [Language::Tr, Language::En] {
            let texts = language.texts();
            let rows = connection_rows(&profile, &session, texts, &Default::default());
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].name, "overview-lane-ethernet");
            assert_eq!(rows[0].title, "Ethernet");
            assert_eq!(rows[0].tone, Tone::Good);
            assert_eq!(
                rows[0].subtitle,
                format!(
                    "ethernet · {} · {} · {}",
                    texts.dashboard.lane_verified,
                    texts.dashboard.role_primary,
                    texts.dashboard.role_in_use
                )
            );
            assert_eq!(
                rows[1].subtitle,
                format!(
                    "vinn · {} · {}",
                    texts.dashboard.lane_verified, texts.dashboard.role_backup
                )
            );
            assert_eq!(rows[1].quota, None, "no usage report yet");
        }
        with_vinn_quota(&mut session, 80, true);
        let texts = Language::Tr.texts();
        let rows = connection_rows(&profile, &session, texts, &Default::default());
        assert_eq!(rows[1].quota, Some(0.8));
        assert_eq!(
            rows[1].quota_status.as_ref().map(|quota| quota.used_bytes),
            Some(80)
        );
        assert!(
            rows[1].subtitle.ends_with(" · Kota %80"),
            "{}",
            rows[1].subtitle
        );
        with_vinn_quota(&mut session, 80, false);
        assert_eq!(
            connection_rows(&profile, &session, texts, &Default::default())[1].quota,
            None
        );
    }

    #[test]
    fn connections_are_not_reported_as_unverified_while_routing_is_off() {
        let profile = profile();
        let mut session = UiSession::new(profile.clone(), true);
        session.handle_daemon(DaemonToUi::ConnectionEstablished { epoch: 1 });
        session.handle_daemon(DaemonToUi::Snapshot {
            epoch: 1,
            status: DaemonStatus {
                generation: 0,
                event_sequence: 0,
                health: HealthReport::inactive(),
                desired_profile_id: None,
                applied_profile_id: None,
                last_error: None,
                primary: RuntimeStatus::default(),
            },
            profiles: vec![profile.clone()],
        });
        let texts = Language::Tr.texts();
        let rows = connection_rows(&profile, &session, texts, &Default::default());
        assert_eq!(rows[0].tone, Tone::Inactive);
        assert_eq!(rows[0].subtitle, "ethernet · Ana bağlantı");
        assert_eq!(rows[1].subtitle, "vinn · Yedek");
    }

    #[test]
    fn connections_name_their_enabled_applications_and_rules() {
        use routelane::domain::{ApplicationSelector, RuleTarget};
        let mut profile = profile();
        let rule = |id: &str, priority, enabled| Rule {
            id: id.into(),
            enabled,
            priority,
            source: RuleSource::Any,
            target: RuleTarget::Domain(format!("{id}.example")),
            action: RuleAction::Route("vinn".into()),
        };
        profile.rules = vec![
            rule("b", 20, true),
            rule("a", 10, true),
            rule("off", 5, false),
            Rule {
                action: RuleAction::Block,
                ..rule("blocked", 1, true)
            },
            Rule {
                source: RuleSource::Application(ApplicationSelector {
                    desktop_id: None,
                    executable_path: "/usr/bin/browser".into(),
                    include_children: true,
                    launch: None,
                }),
                target: RuleTarget::Any,
                ..rule("app", 30, true)
            },
        ];
        let session = UiSession::new(profile.clone(), true);
        let texts = Language::Tr.texts();
        let assigned = |profile: &Profile| {
            connection_rows(profile, &session, texts, &Default::default())
                .into_iter()
                .map(|row| row.assigned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            assigned(&profile),
            [None, Some("Atanan: browser, a.example, b.example".into())]
        );
        profile.rules.push(rule("c", 40, true));
        assert_eq!(
            assigned(&profile)[1].as_deref(),
            Some("Atanan: browser, a.example, b.example +1")
        );
    }

    #[test]
    fn connection_rows_never_claim_health_or_use_without_a_known_snapshot() {
        let profile = profile();
        let session = UiSession::new(profile.clone(), true);
        let texts = Language::En.texts();
        let rows = connection_rows(&profile, &session, texts, &Default::default());
        assert_eq!(rows[0].tone, Tone::Unknown);
        assert_eq!(
            rows[0].subtitle,
            format!(
                "ethernet · {} · {}",
                texts.ux.unknown, texts.dashboard.role_primary
            ),
            "saved roles stay, verified health and current use do not"
        );
        assert_eq!(routing_tone(&session), Tone::Unknown);
    }

    #[test]
    fn enabled_quotas_warn_at_threshold_with_turkish_suffixes_and_english_copy() {
        let profile = profile();
        let mut session = applied_session(&profile);
        for (used, tr, en) in [
            (79, None, None),
            (
                80,
                Some("VINN: kotanın %80'i kullanıldı"),
                Some("VINN: 80% of quota used"),
            ),
            (
                90,
                Some("VINN: kotanın %90'ı kullanıldı"),
                Some("VINN: 90% of quota used"),
            ),
            (
                100,
                Some("VINN: kotanın %100'ü kullanıldı"),
                Some("VINN: 100% of quota used"),
            ),
        ] {
            let id = sent(
                session
                    .begin_request(DaemonRequest::GetUsage { fast_lane: None }, None)
                    .unwrap(),
            );
            session.handle_daemon(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    id,
                    DaemonResult::Usage(UsageReport {
                        lanes: vec![LaneUsage {
                            lane_id: "vinn".into(),
                            interface: "vinn".into(),
                            available: true,
                            today: UsageTotals::default(),
                            daily: vec![],
                            rate: None,
                            recent_rates: vec![],
                            quota: Some(QuotaStatus {
                                settings: LaneQuota {
                                    enabled: true,
                                    limit_bytes: 100,
                                    reset_day: 1,
                                    warn_percent: 80,
                                    stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                                    use_anyway: None,
                                },
                                period_start: LocalDate::parse("2026-11-01").unwrap(),
                                next_reset: LocalDate::parse("2026-12-01").unwrap(),
                                used_bytes: used,
                                measured: UsageTotals::default(),
                            }),
                        }],
                    }),
                ),
            });
            for (language, expected) in [(Language::Tr, tr), (Language::En, en)] {
                let attention = attention_items(&profile, &session, language.texts());
                assert_eq!(
                    attention.items.first().map(|item| item.text.as_str()),
                    expected
                );
                if expected.is_some() {
                    assert_eq!(attention.items[0].action, AttentionAction::Connections);
                }
            }
        }
        let id = sent(
            session
                .begin_request(DaemonRequest::GetUsage { fast_lane: None }, None)
                .unwrap(),
        );
        let mut report = session.usage().unwrap().clone();
        report.lanes[0].quota.as_mut().unwrap().settings.enabled = false;
        session.handle_daemon(DaemonToUi::Response {
            epoch: 1,
            response: DaemonResponse::success(id, DaemonResult::Usage(report)),
        });
        assert!(attention_items(&profile, &session, Language::En.texts())
            .items
            .is_empty());
    }
}
