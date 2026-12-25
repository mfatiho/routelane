use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::thread;
use std::time::Duration;

use crate::ui::i18n::{LanguageTexts, Texts};
use glib::Sender;
use ksni::blocking::TrayMethods;
use routelane::backend::FamilyExit;
use routelane::config::Language;
use routelane::domain::{HealthState, LaneId, Profile};

use crate::ui::{
    connections::interface_icon,
    experience::{dashboard_state, PrimaryAction},
    overview::{health_label, status_copy, traffic_rows},
    primary::primary_overview,
    session::UiSession,
};

pub const APP_ID: &str = "io.github.routelane";
pub const APP_ICON_NAME: &str = "io.github.routelane";

/// More connections than this move to a submenu, so the menu stays short.
const LANES_IN_MENU: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    ShowWindow,
    Routing(TrayRoutingAction),
    ShowOverview,
    ShowLane(LaneId),
    CheckSite,
    AddRule,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRoutingAction {
    Enable,
    Disable,
}

/// One connection in the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayLane {
    id: LaneId,
    label: String,
    icon: &'static str,
}

/// Owned, GTK-free snapshot. Never derive an action from an old applied status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayPresentation {
    language: Language,
    status: String,
    /// The verified applied state in full, for the tooltip.
    details: Vec<String>,
    /// The same in one short line, for the menu.
    exits: Option<String>,
    warnings: Vec<String>,
    lanes: Vec<TrayLane>,
    active: bool,
    action: Option<TrayRoutingAction>,
    /// `None` while the state is unknown: there is nothing to switch yet.
    action_label: Option<&'static str>,
    problem: bool,
    can_quit: bool,
}

impl TrayPresentation {
    pub fn from_session(profile: &Profile, session: &UiSession, language: Language) -> Self {
        let texts = language.texts();
        let dashboard = dashboard_state(profile, session);
        let action = if session.snapshot_known() && dashboard.primary_action_enabled {
            match dashboard.primary_action {
                PrimaryAction::EnableRouting => Some(TrayRoutingAction::Enable),
                PrimaryAction::DisableRouting => Some(TrayRoutingAction::Disable),
                _ => None,
            }
        } else {
            None
        };
        let details = if session.snapshot_known() {
            traffic_rows(profile, session, texts)
                .into_iter()
                .filter(|row| {
                    matches!(
                        row.name,
                        "overview-applied-scope"
                            | "overview-ipv4"
                            | "overview-ipv6"
                            | "overview-backup"
                    )
                })
                .map(|row| {
                    if row.subtitle.is_empty() || row.name == "overview-applied-scope" {
                        row.title
                    } else {
                        format!("{} · {}", row.title, row.subtitle)
                    }
                })
                .collect()
        } else {
            vec![texts.ux.last_known.to_owned()]
        };
        let needs_authorization = session.snapshot_known()
            && !session.is_busy()
            && session.confirmed_status().is_some_and(|s| {
                s.health.state == routelane::domain::HealthState::NeedsAuthorization
                    || s.primary.phase == routelane::backend::RuntimePhase::NeedsReauthorization
            });
        let status = status_copy(session, texts).0;
        let active = session.snapshot_known()
            && session
                .confirmed_status()
                .is_some_and(|status| status.applied_profile_id.is_some());
        Self {
            language,
            exits: exits_line(profile, session, texts),
            warnings: vec![],
            lanes: tray_lanes(profile, session, texts),
            active,
            status: if needs_authorization {
                format!("{status} · {}", texts.dashboard.authorization_required)
            } else {
                status.into()
            },
            details,
            action,
            action_label: match dashboard.primary_action {
                PrimaryAction::DisableRouting => Some(texts.disable_routing),
                PrimaryAction::RefreshStatus => None,
                _ => Some(texts.enable_routing),
            },
            problem: session.last_error().is_some()
                || (session.snapshot_known()
                    && session.confirmed_status().is_some_and(|s| {
                        s.last_error.is_some()
                            || matches!(
                                s.health.state,
                                routelane::domain::HealthState::Failed
                                    | routelane::domain::HealthState::Degraded
                                    | routelane::domain::HealthState::NeedsAuthorization
                            )
                            || s.primary.phase
                                == routelane::backend::RuntimePhase::NeedsReauthorization
                    })),
            can_quit: !session.is_busy(),
        }
    }

    /// Revalidate on the GTK thread as well: the desktop can retain an old menu.
    pub fn allows(&self, action: TrayRoutingAction) -> bool {
        self.action == Some(action)
    }
    pub fn block_for_system_change(&mut self) {
        self.action = None;
        self.can_quit = false;
        self.status = self.language.texts().system_primary.busy.into();
    }
    pub fn add_system_warning(&mut self, message: String) {
        self.problem = true;
        self.warnings.push(message);
    }

    /// Leaving the interface does not stop routing; say so while it runs.
    fn quit_label(&self) -> &'static str {
        let texts = self.language.texts();
        if self.active {
            texts.tray_quit_active
        } else {
            texts.tray_quit
        }
    }

    fn icon(&self) -> &'static str {
        if self.problem {
            "io.github.routelane-attention-symbolic"
        } else if self.active {
            "io.github.routelane-symbolic"
        } else {
            "io.github.routelane-off-symbolic"
        }
    }
}

/// "Exit: Ethernet", or both families when they differ. Only what the helper
/// verified; nothing while routing is off.
fn exits_line(profile: &Profile, session: &UiSession, texts: Texts) -> Option<String> {
    if !session.snapshot_known() {
        return Some(texts.ux.last_known.to_owned());
    }
    let (v4, v6) = primary_overview(profile, session.confirmed_status()).effective?;
    let name = |exit: &FamilyExit| match exit {
        FamilyExit::Lane(id) => profile
            .lanes
            .iter()
            .find(|lane| &lane.id == id)
            .map_or_else(|| id.as_str().to_owned(), |lane| lane.name.clone()),
        FamilyExit::Blocked => texts.site.blocked.to_owned(),
    };
    Some(if v4 == v6 {
        texts.tray_exit.replace("{lane}", &name(&v4))
    } else {
        format!("IPv4: {} · IPv6: {}", name(&v4), name(&v6))
    })
}

/// "VINN — Backup · Quota 62%": saved role, verified use and what needs care.
fn tray_lanes(profile: &Profile, session: &UiSession, texts: Texts) -> Vec<TrayLane> {
    let status = session
        .snapshot_known()
        .then(|| session.confirmed_status())
        .flatten();
    let effective = primary_overview(profile, status).effective;
    let active = status.is_some_and(|status| status.applied_profile_id.is_some());
    profile
        .lanes
        .iter()
        .map(|lane| {
            let mut parts = vec![];
            if profile.routing.primary == routelane::domain::PrimarySelection::Lane(lane.id.clone())
            {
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
            if let Some(health) = status
                .filter(|_| active)
                .and_then(|status| status.health.lanes.get(&lane.id))
                .filter(|health| **health != HealthState::Healthy)
            {
                parts.push(health_label(*health, texts).to_owned());
            }
            if let Some(quota) = session
                .lane_usage(lane)
                .and_then(|usage| usage.quota.as_ref())
                .filter(|quota| quota.settings.enabled)
            {
                let percent =
                    quota.used_bytes as f64 / quota.settings.limit_bytes.max(1) as f64 * 100.0;
                parts.push(
                    texts
                        .usage
                        .quota_badge
                        .replace("{percent}", &format!("{percent:.0}")),
                );
            }
            if status
                .filter(|_| active)
                .is_some_and(|status| status.primary.stopped.contains(&lane.id))
            {
                parts.push(texts.site.stopped.to_owned());
            }
            TrayLane {
                id: lane.id.clone(),
                label: if parts.is_empty() {
                    lane.name.clone()
                } else {
                    format!("{} — {}", lane.name, parts.join(" · "))
                },
                icon: interface_icon(lane.interface.as_str()),
            }
        })
        .collect()
}

struct RouteLaneTray {
    sender: Sender<TrayCommand>,
    view: TrayPresentation,
}

impl ksni::Tray for RouteLaneTray {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }

    fn title(&self) -> String {
        "RouteLane".to_owned()
    }

    fn icon_name(&self) -> String {
        self.view.icon().to_owned()
    }

    #[cfg(debug_assertions)]
    fn icon_theme_path(&self) -> String {
        crate::ui::style::SOURCE_ICONS.to_owned()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: format!("RouteLane · {}", self.view.status),
            description: self
                .view
                .details
                .iter()
                .chain(&self.view.warnings)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n"),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::ShowWindow);
    }

    /// State first, then the one switch, the connections, the frequent tasks
    /// and the window itself.
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;

        let view = &self.view;
        let texts = view.language.texts();
        let mut menu = vec![command(
            &view.status,
            view.icon(),
            true,
            TrayCommand::ShowOverview,
        )];
        menu.extend(view.exits.iter().chain(&view.warnings).map(|line| {
            StandardItem {
                label: escaped(line),
                enabled: false,
                ..Default::default()
            }
            .into()
        }));
        if view.problem {
            menu.push(command(
                texts.dashboard.tray_problem,
                "dialog-warning-symbolic",
                true,
                TrayCommand::ShowOverview,
            ));
        }
        if let Some(label) = view.action_label {
            menu.push(MenuItem::Separator);
            menu.push(
                StandardItem {
                    label: escaped(label),
                    enabled: view.action.is_some(),
                    icon_name: "system-shutdown-symbolic".into(),
                    // The view can change while the menu is open.
                    activate: Box::new(|tray: &mut Self| {
                        if let Some(action) = tray.view.action {
                            tray.send(TrayCommand::Routing(action));
                        }
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        if !view.lanes.is_empty() {
            let lanes = view
                .lanes
                .iter()
                .map(|lane| {
                    command(
                        &lane.label,
                        lane.icon,
                        true,
                        TrayCommand::ShowLane(lane.id.clone()),
                    )
                })
                .collect::<Vec<_>>();
            menu.push(MenuItem::Separator);
            if lanes.len() > LANES_IN_MENU {
                menu.push(
                    SubMenu {
                        label: texts.ux.connections.into(),
                        icon_name: "network-wired-symbolic".into(),
                        submenu: lanes,
                        ..Default::default()
                    }
                    .into(),
                );
            } else {
                menu.extend(lanes);
            }
        }
        menu.extend([
            MenuItem::Separator,
            command(
                texts.tray_check_site,
                "find-location-symbolic",
                true,
                TrayCommand::CheckSite,
            ),
            command(
                texts.tray_add_rule,
                "list-add-symbolic",
                view.can_quit,
                TrayCommand::AddRule,
            ),
            MenuItem::Separator,
            command(
                texts.tray_show,
                "window-new-symbolic",
                true,
                TrayCommand::ShowWindow,
            ),
            StandardItem {
                label: view.quit_label().into(),
                enabled: view.can_quit,
                icon_name: "application-exit-symbolic".to_owned(),
                activate: Box::new(|tray: &mut Self| {
                    if tray.view.can_quit {
                        tray.send(TrayCommand::Quit);
                    }
                }),
                ..Default::default()
            }
            .into(),
        ]);
        menu
    }
}

/// Menus read "_" as a shortcut mark.
fn escaped(label: &str) -> String {
    label.replace('_', "__")
}

fn command(
    label: &str,
    icon: &str,
    enabled: bool,
    command: TrayCommand,
) -> ksni::MenuItem<RouteLaneTray> {
    ksni::menu::StandardItem {
        label: escaped(label),
        icon_name: icon.to_owned(),
        enabled,
        activate: Box::new(move |tray: &mut RouteLaneTray| tray.send(command.clone())),
        ..Default::default()
    }
    .into()
}

impl RouteLaneTray {
    fn send(&self, command: TrayCommand) {
        let _ = self.sender.send(command);
    }
}

pub fn spawn_tray(
    sender: Sender<TrayCommand>,
    initial: TrayPresentation,
    updates: mpsc::Receiver<TrayPresentation>,
) -> Arc<AtomicBool> {
    let is_available = Arc::new(AtomicBool::new(false));
    let is_available_for_thread = is_available.clone();

    thread::spawn(move || {
        let tray = RouteLaneTray {
            sender,
            view: initial,
        };
        match tray.spawn() {
            Ok(handle) => {
                is_available_for_thread.store(true, Ordering::Relaxed);
                while !handle.is_closed() {
                    match updates.recv_timeout(Duration::from_secs(1)) {
                        Ok(mut view) => {
                            // Coalesce renders without blocking the GTK thread on D-Bus.
                            for latest in updates.try_iter() {
                                view = latest;
                            }
                            handle.update(move |tray| {
                                tray.view = view;
                            });
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            handle.shutdown().wait();
                            break;
                        }
                    }
                }
                is_available_for_thread.store(false, Ordering::Relaxed);
            }
            Err(err) => {
                log::warn!("Tray icon başlatılamadı: {}", err);
            }
        }
    });

    is_available
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{i18n::LanguageTexts, overview::tests::applied_session, session::UiSession};
    use routelane::domain::Profile;

    fn profile() -> Profile {
        Profile {
            id: "work".into(),
            name: "Work".into(),
            enabled: true,
            routing: Default::default(),
            lanes: vec![],
            rules: vec![],
        }
    }

    #[test]
    fn unconfirmed_state_cannot_toggle_routing_or_claim_it_is_active() {
        let p = profile();
        let s = UiSession::new(p.clone(), true);
        let view = TrayPresentation::from_session(&p, &s, Language::En);
        assert_eq!(view.action, None);
        assert_ne!(view.status, Language::En.texts().routing_active);
        assert_eq!(view.details, [Language::En.texts().ux.last_known]);
    }

    #[test]
    fn confirmed_active_state_offers_only_deactivation_and_gui_exit_is_explicit() {
        let p = profile();
        let s = applied_session(&p);
        let view = TrayPresentation::from_session(&p, &s, Language::En);
        assert_eq!(view.action, Some(TrayRoutingAction::Disable));
        assert_eq!(view.status, Language::En.texts().routing_active);
        assert!(view.quit_label().contains("routing keeps running"));
        assert_eq!(view.icon(), "io.github.routelane-symbolic");
    }

    #[test]
    fn busy_menu_disables_mutations_and_exit() {
        let p = profile();
        let mut s = applied_session(&p);
        s.begin_request(routelane::ipc::DaemonRequest::Deactivate, None)
            .unwrap();
        let view = TrayPresentation::from_session(&p, &s, Language::Tr);
        assert_eq!(view.action, None);
        assert!(!view.can_quit);
        use ksni::Tray;
        let (sender, _receiver) = glib::MainContext::channel(glib::PRIORITY_DEFAULT);
        let tray = RouteLaneTray { sender, view };
        let menu = tray.menu();
        for label in [
            Language::Tr.texts().disable_routing,
            Language::Tr.texts().tray_quit_active,
            Language::Tr.texts().tray_add_rule,
        ] {
            let item = menu
                .iter()
                .find_map(|item| match item {
                    ksni::MenuItem::Standard(item) if item.label == label => Some(item),
                    _ => None,
                })
                .expect("native menu contains the action");
            assert!(!item.enabled);
        }
    }

    fn labels(menu: &[ksni::MenuItem<RouteLaneTray>]) -> Vec<String> {
        menu.iter()
            .map(|item| match item {
                ksni::MenuItem::Standard(item) => item.label.clone(),
                ksni::MenuItem::SubMenu(menu) => format!("{} ▸", menu.label),
                _ => "—".to_owned(),
            })
            .collect()
    }

    fn lanes(count: usize) -> Vec<routelane::domain::Lane> {
        (0..count)
            .map(|index| routelane::domain::Lane {
                id: format!("lane-{index}").as_str().into(),
                name: format!("Hat_{index}"),
                interface: "missing0".into(),
                fallback_lane: None,
                failure_policy: routelane::domain::LaneFailurePolicy::Block,
            })
            .collect()
    }

    #[test]
    fn the_menu_goes_from_state_to_switch_to_connections_to_tasks() {
        use ksni::Tray;
        let texts = Language::Tr.texts();
        let mut p = profile();
        p.lanes = lanes(2);
        p.routing.primary = routelane::domain::PrimarySelection::Lane("lane-0".into());
        p.routing.backups = vec!["lane-1".into()];
        let s = UiSession::new(p.clone(), true);
        let (sender, _receiver) = glib::MainContext::channel(glib::PRIORITY_DEFAULT);
        let tray = |view| RouteLaneTray {
            sender: sender.clone(),
            view,
        };
        let view = TrayPresentation::from_session(&p, &s, Language::Tr);
        assert_eq!(
            labels(&tray(view).menu()),
            [
                texts.ux.checking,
                texts.ux.last_known,
                "—",
                "Hat__0 — Ana bağlantı",
                "Hat__1 — Yedek",
                "—",
                texts.tray_check_site,
                texts.tray_add_rule,
                "—",
                texts.tray_show,
                texts.tray_quit,
            ]
        );

        p.lanes = lanes(5);
        let view = TrayPresentation::from_session(&p, &s, Language::Tr);
        let menu = tray(view).menu();
        let submenu = format!("{} ▸", texts.ux.connections);
        assert!(labels(&menu).contains(&submenu), "five would fill the menu");
        assert!(!labels(&menu).iter().any(|label| label.starts_with("Hat")));
    }

    #[test]
    fn a_menu_row_sends_its_own_command() {
        use ksni::Tray;
        let mut p = profile();
        p.lanes = lanes(1);
        let s = UiSession::new(p.clone(), true);
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| {
                let (sender, receiver) = glib::MainContext::channel(glib::PRIORITY_DEFAULT);
                let seen = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
                let sink = seen.clone();
                receiver.attach(Some(&context), move |command: TrayCommand| {
                    sink.borrow_mut().push(command);
                    glib::Continue(true)
                });
                let mut tray = RouteLaneTray {
                    sender,
                    view: TrayPresentation::from_session(&p, &s, Language::En),
                };
                let menu = tray.menu();
                for item in &menu {
                    if let ksni::MenuItem::Standard(item) = item {
                        if item.enabled {
                            (item.activate)(&mut tray);
                        }
                    }
                }
                while context.iteration(false) {}
                assert_eq!(
                    *seen.borrow(),
                    [
                        TrayCommand::ShowOverview,
                        TrayCommand::ShowLane("lane-0".into()),
                        TrayCommand::CheckSite,
                        TrayCommand::AddRule,
                        TrayCommand::ShowWindow,
                        TrayCommand::Quit,
                    ]
                );
            })
            .unwrap();
    }

    #[test]
    fn a_system_warning_is_written_in_the_menu_and_changes_the_icon() {
        let p = profile();
        let mut view = TrayPresentation::from_session(&p, &applied_session(&p), Language::En);
        view.add_system_warning("eth0 lost its priority".into());
        assert_eq!(view.icon(), "io.github.routelane-attention-symbolic");
        use ksni::Tray;
        let (sender, _receiver) = glib::MainContext::channel(glib::PRIORITY_DEFAULT);
        let labels = labels(&RouteLaneTray { sender, view }.menu());
        assert!(labels.contains(&"eth0 lost its priority".to_owned()));
        assert!(labels.contains(&Language::En.texts().dashboard.tray_problem.to_owned()));
    }

    #[test]
    fn disconnected_daemon_never_keeps_an_active_menu_or_action() {
        let p = profile();
        let mut s = applied_session(&p);
        s.handle_daemon(crate::models::DaemonToUi::DaemonUnavailable {
            epoch: 1,
            request_id: None,
            error: routelane::ipc::IpcError::new("OFFLINE", "offline"),
        });
        assert!(
            s.confirmed_status().unwrap().applied_profile_id.is_some(),
            "fixture retains stale data"
        );
        let view = TrayPresentation::from_session(&p, &s, Language::En);
        assert_eq!(view.status, Language::En.texts().ux.unknown);
        assert_eq!(view.action, None);
        assert!(!view.allows(TrayRoutingAction::Disable));
        assert!(view.problem);
        assert_eq!(view.details, [Language::En.texts().ux.last_known]);
    }

    #[test]
    fn saved_scope_never_replaces_the_actual_applied_scope_in_the_menu() {
        let mut p = profile();
        let s = applied_session(&p);
        p.routing.unmatched_traffic = routelane::domain::UnmatchedTraffic::UsePrimary;
        for language in [Language::Tr, Language::En] {
            let view = TrayPresentation::from_session(&p, &s, language);
            let line = view
                .details
                .iter()
                .find(|line| line.contains(language.texts().primary.applied_scope))
                .unwrap();
            assert!(line.contains(language.texts().primary.scope_selective));
            assert!(!line.contains(language.texts().primary.scope_use_primary));
        }
    }

    #[test]
    fn reauthorization_is_visible_without_claiming_the_applied_plan_disappeared() {
        let p = profile();
        let mut s = applied_session(&p);
        let mut status = s.confirmed_status().unwrap().clone();
        status.event_sequence += 1;
        status.primary.phase = routelane::backend::RuntimePhase::NeedsReauthorization;
        s.handle_daemon(crate::models::DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![p.clone()],
        });
        for language in [Language::Tr, Language::En] {
            let view = TrayPresentation::from_session(&p, &s, language);
            assert!(view.status.contains(language.texts().routing_active));
            assert!(view
                .status
                .contains(language.texts().dashboard.authorization_required));
            assert!(view.problem);
            assert_eq!(view.action, Some(TrayRoutingAction::Disable));
        }
    }

    #[test]
    fn a_stopped_connection_says_so_in_the_menu() {
        let mut p = profile();
        p.lanes.push(routelane::domain::Lane {
            id: "vinn".into(),
            name: "VINN".into(),
            interface: "usb0".into(),
            fallback_lane: None,
            failure_policy: routelane::domain::LaneFailurePolicy::Block,
        });
        let mut s = applied_session(&p);
        let mut status = s.confirmed_status().unwrap().clone();
        status.primary.stopped.insert("vinn".into());
        s.handle_daemon(crate::DaemonToUi::Snapshot {
            epoch: 1,
            status,
            profiles: vec![p.clone()],
        });
        let view = TrayPresentation::from_session(&p, &s, Language::Tr);
        assert!(
            view.lanes[0].label.ends_with("durduruldu"),
            "{}",
            view.lanes[0].label
        );
    }
}
