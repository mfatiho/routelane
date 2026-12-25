use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use async_channel::{Receiver, Sender};
use gtk4::{self as gtk, prelude::*};
use libadwaita::{self as adw, prelude::*};
use routelane::config::{ConfigRepository, ConfigV4, PersistenceWorker};
use routelane::domain::{HealthState, Profile, Rule, RuleAction, RuleId, RuleSource};
use routelane::ipc::{DaemonRequest, DaemonResult};

use crate::models::{DaemonToUi, UiToDaemon};
use crate::ui::application_editor::open_application_editor;
use crate::ui::application_row::{
    application_action_request, create_compact_application_row, ApplicationAction,
    CompactApplicationRow,
};
use crate::ui::confirm::{confirm_destructive_action, confirm_destructive_action_with_label};
use crate::ui::connections::ConnectionsPage;
use crate::ui::controller::UiController;
use crate::ui::desktop_catalog::{application_display_name, load_catalog, DesktopCatalog};
use crate::ui::events_page::{EventNames, EventsPage};
use crate::ui::experience::{dashboard_state, PrimaryAction};
use crate::ui::form::MenuAction;
use crate::ui::i18n::{LanguageTexts, Texts};
use crate::ui::list_page::ListPage;
use crate::ui::overview::{status_copy, Overview};
use crate::ui::rule_editor::{
    action_text, move_rule, open_rule_editor, rule_matches_query, target_text,
};
use crate::ui::rule_row::{create_compact_rule_row, CompactRuleRow, ReorderDirection};
use crate::ui::session::{same_profile, AfterSave, SaveState, UiSession};
use crate::ui::settings::build_general_settings_dialog;
use crate::ui::shell::{Section, Shell};
use crate::ui::site_check::{open_site_check, SiteCheckActions};
use crate::ui::site_options::SiteOptions;
use crate::ui::tray::{spawn_tray, TrayCommand, TrayPresentation, APP_ICON_NAME};

fn build_shortcuts_window(texts: Texts) -> gtk::ShortcutsWindow {
    // Builder supplies the special GtkBuildable child relationships used by
    // ShortcutsWindow and ShortcutsSection in GTK 4.4.
    let shortcuts = [
        ("&lt;Primary&gt;f", texts.ux.search),
        ("&lt;Primary&gt;n", texts.ux.shortcut_add),
        ("&lt;Primary&gt;k", texts.site.menu),
        ("F5", texts.ux.refresh),
        ("&lt;Alt&gt;1...5", texts.ux.shortcut_sections),
        ("Escape", texts.ux.shortcut_cancel),
        ("F10", texts.ux.main_menu),
        ("&lt;Primary&gt;comma", texts.ux.preferences),
        ("&lt;Primary&gt;question", texts.ux.keyboard_shortcuts),
    ]
    .into_iter()
    .map(|(accelerator, title)| {
        format!(
            r#"<child><object class="GtkShortcutsShortcut">
                <property name="accelerator">{accelerator}</property>
                <property name="title">{}</property>
            </object></child>"#,
            glib::markup_escape_text(title),
        )
    })
    .collect::<String>();
    let xml = format!(
        r#"<interface>
            <object class="GtkShortcutsWindow" id="shortcuts">
                <property name="title">{}</property>
                <property name="modal">true</property>
                <child><object class="GtkShortcutsSection">
                    <property name="name">keyboard-shortcuts-section</property>
                    <property name="section-name">general</property>
                    <property name="title">{}</property>
                    <child><object class="GtkShortcutsGroup">
                        <property name="title">{}</property>
                        {shortcuts}
                    </object></child>
                </object></child>
            </object>
        </interface>"#,
        glib::markup_escape_text(texts.ux.keyboard_shortcuts),
        glib::markup_escape_text(texts.ux.shortcut_general),
        glib::markup_escape_text(texts.ux.shortcut_general),
    );
    gtk::Builder::from_string(&xml)
        .object("shortcuts")
        .expect("the shortcuts window is defined in the builder XML")
}

fn primary_action_is_suggested(action: PrimaryAction) -> bool {
    matches!(action, PrimaryAction::EnableRouting)
}

fn empty_default_profile() -> Profile {
    Profile {
        routing: Default::default(),
        id: "default".into(),
        name: "Default".into(),
        enabled: false,
        lanes: vec![],
        rules: vec![],
    }
}

/// The approved lane order, primary first, by display name.
fn lane_name(profile: &Profile, id: &routelane::domain::LaneId) -> String {
    profile
        .lanes
        .iter()
        .find(|lane| &lane.id == id)
        .map_or_else(|| id.as_str().to_owned(), |lane| lane.name.clone())
}

fn failover_order(profile: &Profile, texts: crate::ui::i18n::PrimaryTexts) -> String {
    let lane_name = |id: &routelane::domain::LaneId| lane_name(profile, id);
    let primary = match &profile.routing.primary {
        routelane::domain::PrimarySelection::FollowSystemDefault => texts.system_default.to_owned(),
        routelane::domain::PrimarySelection::Lane(id) => lane_name(id),
    };
    std::iter::once(primary)
        .chain(profile.routing.backups.iter().map(lane_name))
        .collect::<Vec<_>>()
        .join(" → ")
}

/// What happens to traffic that no rule matches, in the given mode.
pub(crate) fn scope_line(
    mode: routelane::domain::UnmatchedTraffic,
    texts: crate::ui::i18n::PrimaryTexts,
) -> &'static str {
    match mode {
        routelane::domain::UnmatchedTraffic::PreserveSystem => texts.other_traffic_system,
        routelane::domain::UnmatchedTraffic::UsePrimary => texts.other_traffic_primary,
    }
}

fn store_profile(document: &mut ConfigV4, current: Profile) {
    if let Some(stored) = document
        .profiles
        .iter_mut()
        .find(|profile| profile.id == current.id)
    {
        *stored = current;
    } else {
        document.profiles.push(current);
    }
}

/// The daemon keeps only what was last applied, so a saved profile that
/// differs from it may hold newer edits. Follow another client's change only
/// when this profile matched the daemon's copy before that change.
fn follows_daemon(
    selected: &Profile,
    previous: Option<&Profile>,
    current: Option<&Profile>,
) -> bool {
    [previous, current]
        .into_iter()
        .flatten()
        .any(|copy| same_profile(selected, copy))
}

fn reconcile_profiles(
    document: &mut ConfigV4,
    selected: &mut Profile,
    canonical: Vec<Profile>,
    replace_selected: bool,
) {
    for profile in canonical {
        if profile.id == selected.id && !replace_selected {
            continue;
        }
        if profile.id == selected.id {
            *selected = profile.clone();
        }
        store_profile(document, profile);
    }
    document.profiles.sort_by(|a, b| a.id.cmp(&b.id));
}

struct WindowUi {
    window: glib::WeakRef<adw::ApplicationWindow>,
    texts: Texts,
    document: Rc<RefCell<ConfigV4>>,
    profile: Rc<RefCell<Profile>>,
    controller: Rc<UiController>,
    shell: Shell,
    overview: Overview,
    events_page: EventsPage,
    overview_loaded: Cell<bool>,
    /// False while the selected profile is only the built-in empty default.
    loaded_from_file: bool,
    /// The daemon's last reported copy of the selected profile.
    daemon_copy: RefCell<Option<Profile>>,
    rules: ListPage,
    site_options: SiteOptions,
    applications: ListPage,
    connections: ConnectionsPage,
    catalog: RefCell<DesktopCatalog>,
    rendered: RefCell<Option<Profile>>,
    rule_rows: RefCell<BTreeMap<RuleId, CompactRuleRow>>,
    app_rows: RefCell<BTreeMap<RuleId, CompactApplicationRow>>,
    settings: RefCell<Option<adw::PreferencesWindow>>,
    toast: adw::ToastOverlay,
    last_notice: RefCell<Option<String>>,
    #[cfg(test)]
    last_desktop_notice: RefCell<Option<String>>,
    /// Last verified effective exit, to announce each transition once.
    last_effective: RefCell<Option<routelane::backend::FamilyPair<routelane::backend::FamilyExit>>>,
    recovery_dialog_open: Cell<bool>,
    preferences: gtk::gio::SimpleAction,
    tray_updates: mpsc::Sender<TrayPresentation>,
    last_tray: RefCell<Option<TrayPresentation>>,
}

impl WindowUi {
    fn route_from_tray(self: &Rc<Self>, action: crate::ui::tray::TrayRoutingAction) {
        if self.connections.system_primary.is_busy() {
            return;
        }
        let allowed = TrayPresentation::from_session(
            &self.profile.borrow(),
            &self.controller.session(),
            self.texts.language,
        )
        .allows(action);
        if !allowed {
            return;
        }
        if self.present_from_tray().is_some() {
            // Exactly the same preview, confirmation and authorization flow.
            self.shell.primary.emit_clicked();
        }
    }

    /// Shows the window for a tray click. An open dialog comes forward instead
    /// and gets `None`: the click must not bypass, replace or stack on it.
    fn present_from_tray(&self) -> Option<adw::ApplicationWindow> {
        let window = self.window.upgrade()?;
        window.present();
        if let Some(dialog) = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|dialog| {
                dialog.is_visible()
                    && dialog.is_modal()
                    && dialog.transient_for().as_ref() == Some(window.upcast_ref())
            })
        {
            dialog.present();
            return None;
        }
        Some(window)
    }

    fn open_from_tray(self: &Rc<Self>, command: &TrayCommand) {
        let Some(window) = self.present_from_tray() else {
            return;
        };
        let activate = |action: &str, target: Option<&glib::Variant>| {
            if let Err(error) = gtk::prelude::WidgetExt::activate_action(&window, action, target) {
                log::warn!("tray action {action}: {error}");
            }
        };
        match command {
            TrayCommand::ShowOverview => self.shell.select(Section::Overview),
            TrayCommand::ShowLane(id) => {
                self.shell.select(Section::Connections);
                activate("win.show-lane-detail", Some(&id.as_str().to_variant()));
            }
            TrayCommand::CheckSite => activate("win.check-site", None),
            TrayCommand::AddRule if self.editable() => {
                self.shell.select(Section::Rules);
                self.open_rule(None);
            }
            _ => {}
        }
    }

    fn save_profile(self: &Rc<Self>, candidate: Profile) -> bool {
        if self.connections.system_primary.is_busy() {
            return false;
        }
        if let Err(error) = routelane::domain::validate_profile(&candidate) {
            log::warn!("invalid UI candidate: {error:?}");
            return false;
        }
        let mut document = self.document.borrow().clone();
        store_profile(&mut document, candidate.clone());
        let session = self.controller.session();
        let active_here = session
            .confirmed_status()
            .is_some_and(|s| s.applied_profile_id.as_ref() == Some(&candidate.id));
        drop(session);
        // Even disabling a rule can expose a lower-priority route or
        // change the resolved addresses of the remaining domain rules.
        if active_here {
            return self.preview_then_activate(candidate, false);
        }
        let follow_up = AfterSave::None;
        if !self
            .controller
            .save(document.clone(), candidate.clone(), follow_up)
        {
            return false;
        }
        *self.document.borrow_mut() = document;
        *self.profile.borrow_mut() = candidate;
        self.render();
        true
    }

    fn apply(self: &Rc<Self>) {
        if self.connections.system_primary.is_busy() {
            return;
        }
        let profile = self.profile.borrow().clone();
        let first_activation = self
            .controller
            .session()
            .confirmed_status()
            .is_none_or(|status| status.applied_profile_id.is_none());
        let fails_over = profile.routing.automatic_failover && !profile.routing.backups.is_empty();
        self.preview_then_activate(profile, first_activation && fails_over);
    }

    /// Every GUI activation asks the daemon for a read-only preview first.
    /// Nothing is saved or applied until it returns for this exact draft; an
    /// unavailable preview stops here.
    fn preview_then_activate(
        self: &Rc<Self>,
        candidate: Profile,
        failover_disclosure: bool,
    ) -> bool {
        let weak = Rc::downgrade(self);
        let previewed = candidate.clone();
        self.controller.preview(
            candidate,
            Box::new(move |result| {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                match result {
                    Ok(preview) => ui.confirm_impact(previewed, preview, failover_disclosure),
                    Err(error) => {
                        let message = match error.code.as_str() {
                            "DAEMON_PREVIEW_UNAVAILABLE" => {
                                ui.texts.primary.preview_unavailable.to_owned()
                            }
                            "DAEMON_APPLICATION_BLOCK_CONFLICT" => {
                                ui.texts.primary.application_block_conflict.to_owned()
                            }
                            code => {
                                format!("{} ({code})", ui.texts.primary.preview_unavailable)
                            }
                        };
                        ui.toast.add_toast(&adw::Toast::new(&message));
                        ui.render();
                    }
                }
            }),
        )
    }

    /// Discloses the scope, the migration notice, automatic failover and
    /// every preview warning before any save or apply. Declining (Cancel,
    /// Escape or closing) saves and activates nothing.
    fn confirm_impact(
        self: &Rc<Self>,
        candidate: Profile,
        preview: routelane::backend::RoutingPreview,
        failover_disclosure: bool,
    ) {
        use crate::ui::primary::{activation_reasons, ActivationReason};
        use routelane::backend::RoutingWarning;
        let migrated = self.document.borrow().routing_notice_pending;
        let reasons = activation_reasons(&candidate, migrated, &preview);
        if reasons.is_empty() && !failover_disclosure {
            self.activate_now(candidate, false);
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let texts = self.texts.primary;
        let mut paragraphs = vec![];
        if failover_disclosure {
            paragraphs.push(
                texts
                    .activation_order
                    .replace("{}", &failover_order(&candidate, texts)),
            );
            paragraphs.push(texts.activation_body.to_owned());
        }
        paragraphs.push(scope_line(candidate.routing.unmatched_traffic, texts).to_owned());
        for reason in &reasons {
            paragraphs.push(match reason {
                ActivationReason::Migrated => texts.impact_migrated.to_owned(),
                ActivationReason::UsePrimary => texts.impact_use_primary.to_owned(),
                ActivationReason::AutomaticAddresses => texts.impact_automatic_addresses.to_owned(),
                ActivationReason::QuotaStop(lanes) => {
                    let names = lanes
                        .iter()
                        .map(|id| lane_name(&candidate, id))
                        .collect::<Vec<_>>();
                    texts
                        .impact_quota_stop
                        .replace("{lanes}", &names.join(", "))
                }
                ActivationReason::RuleDns(connections) => {
                    let lines = connections.iter().map(|(lane, sites)| {
                        let sites = sites.iter().map(String::as_str).collect::<Vec<_>>();
                        let lane = lane.as_ref().map_or(texts.system_default.to_owned(), |id| {
                            lane_name(&candidate, id)
                        });
                        format!("\n{lane}: {}", sites.join(", "))
                    });
                    std::iter::once(texts.impact_rule_dns.to_owned())
                        .chain(lines)
                        .collect()
                }
                ActivationReason::Warning(RoutingWarning::LocalNetworkRule {
                    rule_id,
                    network,
                }) => texts
                    .impact_local_network
                    .replace("{rule}", rule_id.as_str())
                    .replace("{network}", &network.to_string()),
                ActivationReason::Warning(RoutingWarning::AllTrafficRule { rule_id }) => {
                    texts.impact_all_traffic.replace("{rule}", rule_id.as_str())
                }
            });
        }
        paragraphs.push(texts.impact_footer.to_owned());
        let heading = if reasons.is_empty() {
            texts.activation_heading
        } else {
            texts.impact_heading
        };
        let weak = Rc::downgrade(self);
        let cancelled = Rc::downgrade(self);
        crate::ui::confirm::confirm_action(
            &window,
            self.texts,
            heading,
            &paragraphs.join("\n\n"),
            self.texts.enable_routing,
            crate::ui::confirm::ENABLE_ROUTING_TONE,
            Rc::new(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.activate_now(candidate.clone(), true);
                }
            }),
            Rc::new(move || {
                if let Some(ui) = cancelled.upgrade() {
                    ui.render();
                }
            }),
        );
    }

    /// Opens a connection that its quota stopped, until the quota renews.
    fn use_anyway(&self, lane_id: &routelane::domain::LaneId) {
        let quota = {
            let profile = self.profile.borrow();
            let session = self.controller.session();
            let lane = profile.lanes.iter().find(|lane| &lane.id == lane_id);
            lane.and_then(|lane| session.lane_usage(lane))
                .and_then(|usage| usage.quota.as_ref())
                .map(|quota| routelane::usage::quota::LaneQuota {
                    use_anyway: Some(quota.period_start),
                    ..quota.settings.clone()
                })
        };
        let (toast, failed) = (self.toast.clone(), self.texts.ux.request_failed);
        let sent = quota.is_some()
            && self.controller.save_quota(
                lane_id.clone(),
                quota,
                None,
                Box::new(move |result| {
                    if result.is_err() {
                        toast.add_toast(&adw::Toast::new(failed));
                    }
                }),
            );
        if !sent {
            self.toast.add_toast(&adw::Toast::new(failed));
        }
    }

    /// Saves and applies the previewed draft; a stale preview sends nothing.
    fn activate_now(self: &Rc<Self>, candidate: Profile, acknowledged: bool) {
        let mut document = self.document.borrow().clone();
        if acknowledged {
            document.routing_notice_pending = false;
        }
        store_profile(&mut document, candidate.clone());
        if self
            .controller
            .confirm_activation(document.clone(), candidate.clone())
        {
            *self.document.borrow_mut() = document;
            *self.profile.borrow_mut() = candidate;
        }
        self.render();
    }

    /// Announces each verified change of the effective IPv4 exit once, as a
    /// toast and a desktop notification; never a dialog.
    fn announce_primary_transition(&self, status: Option<&routelane::ipc::DaemonStatus>) {
        use routelane::backend::FamilyExit;
        let Some(decision) = status.and_then(|status| status.primary.decision.clone()) else {
            return;
        };
        let previous = self
            .last_effective
            .replace(Some(decision.effective.clone()));
        let Some(previous) = previous else {
            return;
        };
        if previous.v4 == decision.effective.v4 {
            return;
        }
        let profile = self.profile.borrow();
        let message = match &decision.effective.v4 {
            FamilyExit::Blocked => self.texts.primary.blocked_notice.to_owned(),
            FamilyExit::Lane(id) if decision.preferred.v4.as_ref() == Some(id) => {
                self.texts.primary.failback_notice.to_owned()
            }
            FamilyExit::Lane(id) => self.texts.primary.failover_notice.replace(
                "{}",
                &profile
                    .lanes
                    .iter()
                    .find(|lane| &lane.id == id)
                    .map_or_else(|| id.as_str().to_owned(), |lane| lane.name.clone()),
            ),
        };
        self.toast.add_toast(&adw::Toast::new(&message));
        if let Some(application) = self
            .window
            .upgrade()
            .and_then(|window| window.application())
        {
            let notification = gtk::gio::Notification::new(self.texts.primary.title);
            notification.set_body(Some(&message));
            application.send_notification(Some("routelane-primary"), &notification);
        }
    }

    fn save_rule(self: &Rc<Self>, rule: Rule) -> bool {
        let mut candidate = self.profile.borrow().clone();
        if let Some(existing) = candidate
            .rules
            .iter_mut()
            .find(|existing| existing.id == rule.id)
        {
            *existing = rule;
        } else {
            candidate.rules.push(rule);
        }
        self.save_profile(candidate)
    }

    fn toggle(self: &Rc<Self>, id: RuleId, enabled: bool) {
        let mut candidate = self.profile.borrow().clone();
        let Some(rule) = candidate.rules.iter_mut().find(|rule| rule.id == id) else {
            return;
        };
        if rule.enabled == enabled {
            return;
        }
        rule.enabled = enabled;
        if !self.save_profile(candidate) {
            self.rendered.borrow_mut().take();
            self.render();
        }
    }

    fn open_site_check(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let (ask, add_rule, reapply) = (
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
        );
        open_site_check(
            &window,
            self.texts,
            self.profile.borrow().clone(),
            SiteCheckActions {
                ask: Rc::new(move |host, reply| {
                    if let Some(ui) = ask.upgrade() {
                        ui.controller.explain(host, reply);
                    }
                }),
                add_rule: Rc::new(move |host| {
                    if let Some(ui) = add_rule.upgrade() {
                        ui.open_rule_for(None, &host);
                    }
                }),
                reapply: Rc::new(move || {
                    // Same condition as the Overview button.
                    if let Some(ui) = reapply.upgrade().filter(|ui| ui.editable()) {
                        ui.apply();
                    }
                }),
            },
        );
    }

    fn open_rule(self: &Rc<Self>, editing: Option<RuleId>) {
        self.open_rule_for(editing, "");
    }

    fn open_rule_for(self: &Rc<Self>, editing: Option<RuleId>, suggested: &str) {
        if !self.editable() {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        open_rule_editor(
            &window,
            self.texts,
            self.profile.clone(),
            editing,
            suggested,
            Rc::new(move |rule| weak.upgrade().is_some_and(|ui| ui.save_rule(rule))),
        );
    }

    fn open_application(self: &Rc<Self>, editing: Option<RuleId>) {
        if !self.editable() {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        open_application_editor(
            &window,
            self.texts,
            self.profile.clone(),
            editing,
            Rc::new(move |rule| weak.upgrade().is_some_and(|ui| ui.save_rule(rule))),
        );
    }

    fn editable(&self) -> bool {
        let session = self.controller.session();
        session.config_writable()
            && session.snapshot_known()
            && !session.is_busy()
            && !self.connections.system_primary.is_busy()
    }

    fn delete(self: &Rc<Self>, id: RuleId) {
        if !self.editable() {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let current = self
            .profile
            .borrow()
            .rules
            .iter()
            .find(|rule| rule.id == id)
            .cloned();
        let Some(rule) = current else {
            return;
        };
        let title = match &rule.source {
            RuleSource::Application(selector) => {
                application_display_name(selector, &self.catalog.borrow())
            }
            _ => target_text(&rule.target),
        };
        let weak = Rc::downgrade(self);
        confirm_destructive_action(
            &window,
            self.texts,
            self.texts.confirm_delete_rule_heading,
            &title,
            Rc::new(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                let mut candidate = ui.profile.borrow().clone();
                if !candidate.rules.iter().any(|rule| rule.id == id) {
                    return;
                }
                candidate.rules.retain(|rule| rule.id != id);
                ui.save_profile(candidate);
            }),
        );
    }

    fn move_rule(self: &Rc<Self>, id: RuleId, direction: ReorderDirection) {
        if !self.editable() {
            return;
        }
        let mut candidate = self.profile.borrow().clone();
        if move_rule(&mut candidate, &id, direction) {
            self.save_profile(candidate);
        }
    }

    fn application_action(self: &Rc<Self>, id: RuleId, action: ApplicationAction) {
        if self.connections.system_primary.is_busy() {
            return;
        }
        let profile = self.profile.borrow().clone();
        let Some(rule) = profile.rules.iter().find(|rule| rule.id == id) else {
            return;
        };
        if !self
            .controller
            .session()
            .application_actions_enabled(&profile, rule)
        {
            return;
        }
        let request = application_action_request(profile.id.clone(), id, action);
        if action == ApplicationAction::Launch {
            self.controller.request(request, Some(profile));
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        crate::ui::confirm::confirm_action(
            &window,
            self.texts,
            self.texts.ux.adopt_confirm,
            self.texts.ux.scope_warning,
            self.texts.ux.adopt_confirm,
            crate::ui::confirm::ADOPT_APPLICATION_TONE,
            Rc::new(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.controller
                        .request(request.clone(), Some(ui.profile.borrow().clone()));
                }
            }),
            Rc::new(|| {}),
        );
    }

    fn menu(self: &Rc<Self>, rule: &Rule, index: usize, total: usize) -> Vec<MenuAction> {
        let mut actions: Vec<MenuAction> = vec![];
        let weak = Rc::downgrade(self);
        let id = rule.id.clone();
        let app = matches!(rule.source, RuleSource::Application(_));
        actions.push((
            self.texts.ux.edit,
            true,
            Rc::new(move || {
                if let Some(ui) = weak.upgrade() {
                    if app {
                        ui.open_application(Some(id.clone()));
                    } else {
                        ui.open_rule(Some(id.clone()));
                    }
                }
            }),
        ));
        if app {
            let weak = Rc::downgrade(self);
            let id = rule.id.clone();
            let eligible = self
                .controller
                .session()
                .application_actions_enabled(&self.profile.borrow(), rule);
            actions.push((
                self.texts.ux.adopt_confirm,
                eligible,
                Rc::new(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.application_action(id.clone(), ApplicationAction::AdoptRunningProcesses);
                    }
                }),
            ));
        } else {
            for (label, direction, allowed) in [
                (self.texts.move_rule_up, ReorderDirection::Up, index > 0),
                (
                    self.texts.move_rule_down,
                    ReorderDirection::Down,
                    index + 1 < total,
                ),
            ] {
                let weak = Rc::downgrade(self);
                let id = rule.id.clone();
                actions.push((
                    label,
                    allowed,
                    Rc::new(move || {
                        if let Some(ui) = weak.upgrade() {
                            ui.move_rule(id.clone(), direction);
                        }
                    }),
                ));
            }
        }
        let weak = Rc::downgrade(self);
        let id = rule.id.clone();
        actions.push((
            self.texts.delete,
            true,
            Rc::new(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.delete(id.clone());
                }
            }),
        ));
        actions
    }

    fn rebuild_rows(self: &Rc<Self>, profile: &Profile) {
        for row in self.rule_rows.borrow_mut().values() {
            self.rules.group.remove(&row.row);
        }
        for row in self.app_rows.borrow_mut().values() {
            self.applications.group.remove(&row.row);
        }
        self.rule_rows.borrow_mut().clear();
        self.app_rows.borrow_mut().clear();
        let mut ordered = profile.rules.clone();
        ordered.sort_by(Rule::execution_cmp);
        for (index, rule) in ordered.iter().enumerate() {
            let weak = Rc::downgrade(self);
            let on_toggle: Rc<dyn Fn(RuleId, bool)> = Rc::new(move |id, enabled| {
                if let Some(ui) = weak.upgrade() {
                    ui.toggle(id, enabled);
                }
            });
            let actions = self.menu(rule, index, ordered.len());
            let subtitle = action_text(&rule.action, &profile.lanes, self.texts);
            // The row opens the same editor as its menu.
            let edit = {
                let weak = Rc::downgrade(self);
                let id = rule.id.clone();
                let app = matches!(rule.source, RuleSource::Application(_));
                move |_: &adw::ActionRow| {
                    if let Some(ui) = weak.upgrade() {
                        if app {
                            ui.open_application(Some(id.clone()));
                        } else {
                            ui.open_rule(Some(id.clone()));
                        }
                    }
                }
            };
            match &rule.source {
                RuleSource::Any => {
                    let row = create_compact_rule_row(
                        rule,
                        &target_text(&rule.target),
                        &subtitle,
                        self.texts,
                        on_toggle,
                        actions,
                    );
                    row.row
                        .add_prefix(&crate::ui::rule_row::action_icon(&rule.action));
                    row.row.set_activatable(true);
                    row.row.connect_activated(edit);
                    self.rules.group.add(&row.row);
                    self.rule_rows.borrow_mut().insert(rule.id.clone(), row);
                }
                RuleSource::Application(selector) => {
                    let title = application_display_name(selector, &self.catalog.borrow());
                    let catalog = self.catalog.borrow();
                    let icon = catalog
                        .find(selector)
                        .and_then(|choice| choice.icon_name.as_deref())
                        .unwrap_or("application-x-executable-symbolic");
                    let weak = Rc::downgrade(self);
                    let id = rule.id.clone();
                    let row = create_compact_application_row(
                        rule,
                        (&title, icon),
                        &subtitle,
                        self.texts,
                        on_toggle,
                        Rc::new(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.application_action(id.clone(), ApplicationAction::Launch);
                            }
                        }),
                        actions,
                    );
                    if let RuleAction::Route(lane) = &rule.action {
                        let lanes = profile
                            .lanes
                            .iter()
                            .map(|lane| (lane.id.clone(), lane.name.clone()))
                            .collect::<Vec<_>>();
                        row.row.set_tooltip_text(Some(
                            &crate::ui::application_row::application_subtitle(
                                lane,
                                &lanes,
                                self.texts.application_scope_prefix,
                                self.texts.application_scope_suffix,
                            ),
                        ));
                    }
                    row.row.set_activatable(true);
                    row.row.connect_activated(edit);
                    self.applications.group.add(&row.row);
                    self.app_rows.borrow_mut().insert(rule.id.clone(), row);
                }
            }
        }
    }

    fn filter(&self) {
        let profile = self.profile.borrow();
        let query = self.rules.search.text();
        let mut visible = 0;
        for rule in &profile.rules {
            if let Some(row) = self.rule_rows.borrow().get(&rule.id) {
                let matches = rule_matches_query(rule, &profile.lanes, &query);
                row.row.set_visible(matches);
                if matches {
                    visible += 1;
                }
            }
        }
        self.rules
            .set_empty(self.rule_rows.borrow().is_empty(), visible == 0);
        let query = self.applications.search.text().to_lowercase();
        let mut visible = 0;
        for rule in &profile.rules {
            if let Some(row) = self.app_rows.borrow().get(&rule.id) {
                let name = match &rule.source {
                    RuleSource::Application(selector) => {
                        application_display_name(selector, &self.catalog.borrow())
                    }
                    _ => String::new(),
                };
                let matches = name.to_lowercase().contains(query.trim())
                    || action_text(&rule.action, &profile.lanes, self.texts)
                        .to_lowercase()
                        .contains(query.trim());
                row.row.set_visible(matches);
                if matches {
                    visible += 1;
                }
            }
        }
        self.applications
            .set_empty(self.app_rows.borrow().is_empty(), visible == 0);
    }

    fn render(self: &Rc<Self>) {
        let profile = self.profile.borrow().clone();
        let rebuild = self.rendered.borrow().as_ref() != Some(&profile);
        let view = rebuild.then(|| {
            (
                self.rules.remember_view(),
                self.applications.remember_view(),
            )
        });
        if rebuild {
            self.rebuild_rows(&profile);
            *self.rendered.borrow_mut() = Some(profile.clone());
        }
        let session = self.controller.session();
        let state = dashboard_state(&profile, &session);
        let (title, detail) = status_copy(&session, self.texts);
        let mut tray = TrayPresentation::from_session(&profile, &session, self.texts.language);
        let system_warning = self.connections.system_primary.attention();
        if let Some(message) = &system_warning {
            tray.add_system_warning(message.clone());
        }
        self.overview
            .set_system_attention(system_warning.as_deref());
        let system_busy = self.connections.system_primary.is_busy();
        if system_busy {
            tray.block_for_system_change();
        }
        self.shell.set_status(
            title,
            if system_busy {
                self.texts.system_primary.busy
            } else {
                detail
            },
        );
        let tone = crate::ui::overview::routing_tone(&session);
        self.shell.indicator.set_state(
            tone,
            crate::ui::shell::indicator_description(tone, self.texts),
        );
        if primary_action_is_suggested(state.primary_action) {
            self.shell.primary.add_css_class("suggested-action");
        } else {
            self.shell.primary.remove_css_class("suggested-action");
        }
        if self.last_tray.borrow().as_ref() != Some(&tray) {
            let _ = self.tray_updates.send(tray.clone());
            *self.last_tray.borrow_mut() = Some(tray);
        }
        let primary_label = match state.primary_action {
            PrimaryAction::OpenConnections => self.texts.ux.add_connection,
            PrimaryAction::OpenRuleDialog => self.texts.add_rule,
            PrimaryAction::ReviewDefinitions => self.texts.ux.review_definitions,
            PrimaryAction::RefreshStatus => self.texts.ux.refresh,
            PrimaryAction::EnableRouting => self.texts.dashboard.enable,
            PrimaryAction::DisableRouting => self.texts.dashboard.disable,
        };
        self.shell.primary.set_label(primary_label);
        let full_action = match state.primary_action {
            PrimaryAction::EnableRouting => self.texts.enable_routing,
            PrimaryAction::DisableRouting => self.texts.disable_routing,
            _ => primary_label,
        };
        self.shell
            .primary
            .update_property(&[gtk::accessible::Property::Label(full_action)]);
        self.shell.primary.set_tooltip_text(Some(full_action));
        self.shell
            .primary
            .set_sensitive(state.primary_action_enabled && !system_busy);
        let editable = session.config_writable()
            && session.snapshot_known()
            && !session.is_busy()
            && !system_busy;
        self.preferences
            .set_enabled(session.config_writable() && !session.is_busy() && !system_busy);
        self.rules.add.set_sensitive(editable);
        self.rules.group.set_sensitive(editable);
        self.site_options.update(
            &profile,
            editable,
            routelane::dns::links::programs_use_local_resolver(),
        );
        self.applications.add.set_sensitive(editable);
        for rule in &profile.rules {
            if let Some(row) = self.app_rows.borrow().get(&rule.id) {
                row.enabled.set_sensitive(editable);
                row.menu.set_sensitive(editable);
                let supported = match &rule.source {
                    RuleSource::Application(selector) => self
                        .catalog
                        .borrow()
                        .find(selector)
                        .is_none_or(|choice| choice.unsupported_reason.is_none()),
                    _ => false,
                };
                let eligible = supported
                    && !system_busy
                    && session.application_actions_enabled(&profile, rule);
                if let Some(adopt) =
                    crate::ui::form::menu_action(&row.menu, self.texts.ux.adopt_confirm)
                {
                    adopt.set_sensitive(eligible);
                }
                row.launch.set_sensitive(eligible);
                row.launch
                    .set_tooltip_text((!eligible).then_some(self.texts.ux.app_needs_apply));
                let lane_healthy = match &rule.action {
                    RuleAction::Route(id) => session
                        .confirmed_status()
                        .and_then(|s| s.health.lanes.get(id))
                        .is_some_and(|health| *health == HealthState::Healthy),
                    _ => false,
                };
                row.launch.set_label(if lane_healthy {
                    self.texts.ux.launch
                } else {
                    self.texts.ux.launch_neutral
                });
                row.row.set_sensitive(!session.is_busy() && !system_busy);
            }
        }
        self.overview.update(&profile, &session);
        self.overview.reapply.set_sensitive(editable);
        self.events_page.update(&profile, session.events());
        self.connections.update(editable);
        let status = session.confirmed_status().cloned();
        drop(session);
        self.announce_primary_transition(status.as_ref());
        self.filter();
        if let Some((rules, apps)) = view {
            self.rules.restore_view(&rules);
            self.applications.restore_view(&apps);
        }
        let completed = self.controller.last_completed_id();
        if completed.is_some() && *self.last_notice.borrow() != completed {
            *self.last_notice.borrow_mut() = completed;
            let session = self.controller.session();
            let message = match session.last_result() {
                Some(DaemonResult::ApplicationLaunched(result)) => {
                    Some(format!("{} · PID {}", self.texts.ux.starting, result.pid))
                }
                Some(DaemonResult::ApplicationProcessesAdopted(result)) => Some(format!(
                    "{}: {} · {}: {}",
                    self.texts.ux.adopting,
                    result.adopted_count,
                    self.texts.ux.disabled,
                    result.skipped_count
                )),
                _ => None,
            };
            if let Some(message) = message {
                self.toast.add_toast(&adw::Toast::new(&message));
            }
        }
        self.ask_recovery();
    }

    fn ask_recovery(self: &Rc<Self>) {
        if !self.controller.recovery_available() || self.recovery_dialog_open.replace(true) {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            self.recovery_dialog_open.set(false);
            return;
        };
        let weak = Rc::downgrade(self);
        let cancel = Rc::downgrade(self);
        confirm_destructive_action_with_label(
            &window,
            self.texts,
            self.texts.orphan_recovery_heading,
            self.texts.orphan_recovery_body,
            self.texts.recover_and_retry,
            Rc::new(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.controller.confirm_recovery();
                    ui.recovery_dialog_open.set(false);
                }
            }),
            Rc::new(move || {
                if let Some(ui) = cancel.upgrade() {
                    ui.controller.cancel_recovery();
                    ui.recovery_dialog_open.set(false);
                }
            }),
        );
    }

    fn receive(self: &Rc<Self>, message: DaemonToUi) {
        let snapshot = matches!(message, DaemonToUi::Snapshot { .. });
        self.controller.receive(message);
        if !self.controller.session().snapshot_known() {
            self.overview_loaded.set(false);
        }
        if snapshot && self.controller.session().snapshot_known() {
            let session = self.controller.session();
            let canonical = session.daemon_profiles().to_vec();
            let idle = session.save_state() == SaveState::Clean && !session.is_busy();
            drop(session);
            let daemon_copy = canonical
                .iter()
                .find(|profile| profile.id == self.profile.borrow().id)
                .cloned();
            let replace_selected = idle
                && (!self.loaded_from_file
                    || follows_daemon(
                        &self.profile.borrow(),
                        self.daemon_copy.borrow().as_ref(),
                        daemon_copy.as_ref(),
                    ));
            if daemon_copy.is_some() {
                *self.daemon_copy.borrow_mut() = daemon_copy;
            }
            reconcile_profiles(
                &mut self.document.borrow_mut(),
                &mut self.profile.borrow_mut(),
                canonical,
                replace_selected,
            );
        }
        self.render();
        if snapshot
            && self.controller.session().snapshot_known()
            && !self.overview_loaded.replace(true)
        {
            self.controller.refresh_usage(None);
            self.controller.refresh_events(self.events_page.category());
        }
    }

    /// Re-reads status, usage and events; changes nothing.
    fn refresh(&self) {
        self.controller.refresh();
        self.controller.refresh_usage(None);
        self.controller.refresh_events(self.events_page.category());
    }

    fn open_settings(self: &Rc<Self>) {
        if let Some(dialog) = self.settings.borrow().as_ref() {
            dialog.present();
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let language = self.document.borrow().language;
        let dialog = build_general_settings_dialog(
            &window,
            self.texts,
            language,
            Rc::new(move |language| {
                if let Some(ui) = weak.upgrade() {
                    let mut document = ui.document.borrow().clone();
                    document.language = language;
                    if ui.controller.save(
                        document.clone(),
                        ui.profile.borrow().clone(),
                        AfterSave::QuitApplication,
                    ) {
                        *ui.document.borrow_mut() = document;
                    }
                }
            }),
        );
        *self.settings.borrow_mut() = Some(dialog.clone());
        dialog.present();
    }
}

pub fn build_window(
    app: &adw::Application,
    sender: Sender<UiToDaemon>,
    receiver: Receiver<DaemonToUi>,
) -> adw::ApplicationWindow {
    build_window_with_repository(app, sender, receiver, ConfigRepository::user_default())
}

fn build_window_with_repository(
    app: &adw::Application,
    sender: Sender<UiToDaemon>,
    receiver: Receiver<DaemonToUi>,
    repository: ConfigRepository,
) -> adw::ApplicationWindow {
    let (mut document, load_error) = match repository.load() {
        Ok(document) => (document, None),
        Err(error) => (ConfigV4::default(), Some(error.to_string())),
    };
    let loaded_from_file = !document.profiles.is_empty();
    if !loaded_from_file {
        document.profiles.push(empty_default_profile());
    }
    let language = document.language;
    let texts = language.texts();
    let profile = Rc::new(RefCell::new(document.profiles[0].clone()));
    let mut session = UiSession::new(profile.borrow().clone(), load_error.is_none());
    if let Some(error) = &load_error {
        session.configuration_failed(error.clone());
    }
    let controller = UiController::new(
        session,
        sender,
        load_error
            .is_none()
            .then(|| PersistenceWorker::spawn(repository)),
    );
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("RouteLane")
        .default_width(900)
        .default_height(720)
        .build();
    gtk::Window::set_default_icon_name(APP_ICON_NAME);
    crate::ui::style::install();
    let header = adw::HeaderBar::new();
    let shell = Shell::new(texts);
    header.set_title_widget(Some(&shell.status));
    header.pack_start(&shell.indicator.area);
    header.pack_start(&shell.primary);
    let menu = gtk::gio::Menu::new();
    menu.append(Some(texts.site.menu), Some("win.check-site"));
    menu.append(Some(texts.ux.preferences), Some("win.preferences"));
    menu.append(
        Some(texts.ux.keyboard_shortcuts),
        Some("win.show-help-overlay"),
    );
    menu.append(Some(texts.ux.about_routelane), Some("win.about"));
    let main_menu = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(texts.ux.main_menu)
        .menu_model(&menu)
        .build();
    main_menu.set_widget_name("main-menu");
    main_menu.set_primary(true);
    main_menu.update_property(&[gtk::accessible::Property::Label(texts.ux.main_menu)]);
    header.pack_end(&main_menu);
    let preferences = gtk::gio::SimpleAction::new("preferences", None);
    window.add_action(&preferences);
    app.set_accels_for_action("win.preferences", &["<Primary>comma"]);
    window.set_help_overlay(Some(&build_shortcuts_window(texts)));
    app.set_accels_for_action("win.show-help-overlay", &["<Primary>question"]);
    let about = gtk::gio::SimpleAction::new("about", None);
    let parent = window.downgrade();
    about.connect_activate(move |_, _| {
        let Some(parent) = parent.upgrade() else {
            return;
        };
        let dialog = gtk::AboutDialog::builder()
            .transient_for(&parent)
            .modal(true)
            .title(texts.ux.about_routelane)
            .program_name("RouteLane")
            .version(crate::ui::settings::app_version())
            .comments(texts.ux.about_comment)
            .license_type(gtk::License::Gpl30Only)
            .logo_icon_name(APP_ICON_NAME)
            .website("https://github.com/routelane/routelane")
            .build();
        dialog.present();
    });
    window.add_action(&about);
    let overview = Overview::new(texts);
    let rules = ListPage::new(texts, Section::Rules);
    let site_options = SiteOptions::new(texts);
    rules.body.append(&site_options.root);
    let applications = ListPage::new(texts, Section::Applications);
    let weak_slot = Rc::new(RefCell::new(Weak::<WindowUi>::new()));
    let save_slot = weak_slot.clone();
    let connections = ConnectionsPage::new(
        &window,
        texts,
        profile.clone(),
        Rc::new(move |candidate| {
            save_slot
                .borrow()
                .upgrade()
                .is_some_and(|ui| ui.save_profile(candidate))
        }),
        controller.clone(),
    );
    let events_page = EventsPage::new(&window, texts, controller.clone());
    shell.add_page(Section::Overview, &overview.root);
    shell.add_fixed_page(Section::Rules, &rules.root);
    shell.add_fixed_page(Section::Applications, &applications.root);
    shell.add_page(Section::Connections, &connections.list.root);
    shell.add_page(Section::Events, &events_page.root);
    let toast = adw::ToastOverlay::new();
    toast.set_child(Some(&shell.root));
    toast.set_vexpand(true);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&header);
    body.append(&toast);
    window.set_content(Some(&body));
    let (tray_updates, tray_update_receiver) = mpsc::channel();
    let ui = Rc::new(WindowUi {
        window: window.downgrade(),
        texts,
        document: Rc::new(RefCell::new(document)),
        profile,
        controller: controller.clone(),
        shell,
        overview,
        events_page,
        overview_loaded: Cell::new(false),
        loaded_from_file,
        daemon_copy: RefCell::new(None),
        rules,
        site_options,
        applications,
        connections,
        catalog: RefCell::new(DesktopCatalog::default()),
        rendered: RefCell::new(None),
        rule_rows: RefCell::new(BTreeMap::new()),
        app_rows: RefCell::new(BTreeMap::new()),
        settings: RefCell::new(None),
        toast,
        last_notice: RefCell::new(None),
        #[cfg(test)]
        last_desktop_notice: RefCell::new(None),
        last_effective: RefCell::new(None),
        recovery_dialog_open: Cell::new(false),
        preferences,
        tray_updates,
        last_tray: RefCell::new(None),
    });
    *weak_slot.borrow_mut() = Rc::downgrade(&ui);
    let weak = Rc::downgrade(&ui);
    ui.connections
        .system_primary
        .connect_changed(Rc::new(move || {
            if let Some(ui) = weak.upgrade() {
                ui.render();
            }
        }));
    #[cfg(test)]
    tests::LAST_UI.with(|slot| *slot.borrow_mut() = Rc::downgrade(&ui));
    let weak = Rc::downgrade(&ui);
    controller.connect_changed(Rc::new(move || {
        if let Some(ui) = weak.upgrade() {
            ui.render();
        }
    }));
    let app_quit = app.clone();
    controller.connect_quit(Rc::new(move || app_quit.quit()));
    let weak = Rc::downgrade(&ui);
    ui.shell.primary.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            let state = dashboard_state(&ui.profile.borrow(), &ui.controller.session());
            if !state.primary_action_enabled || ui.connections.system_primary.is_busy() {
                return;
            }
            match state.primary_action {
                PrimaryAction::OpenConnections => {
                    ui.shell.select(Section::Connections);
                    ui.connections.open_add();
                }
                PrimaryAction::OpenRuleDialog => {
                    ui.shell.select(Section::Rules);
                    ui.open_rule(None);
                }
                PrimaryAction::ReviewDefinitions => {
                    ui.shell.select(
                        if ui
                            .profile
                            .borrow()
                            .rules
                            .iter()
                            .any(|rule| matches!(rule.source, RuleSource::Any))
                        {
                            Section::Rules
                        } else {
                            Section::Applications
                        },
                    );
                }
                PrimaryAction::RefreshStatus => ui.controller.refresh(),
                PrimaryAction::EnableRouting => ui.apply(),
                PrimaryAction::DisableRouting => {
                    ui.controller.request(DaemonRequest::Deactivate, None);
                }
            }
        }
    });
    for (button, section) in [
        (ui.rules.add.clone(), Section::Rules),
        (ui.applications.add.clone(), Section::Applications),
    ] {
        let weak = Rc::downgrade(&ui);
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                if section == Section::Rules {
                    ui.open_rule(None);
                } else {
                    ui.open_application(None);
                }
            }
        });
    }
    let weak = Rc::downgrade(&ui);
    ui.site_options.connect_changed(move |option, enabled| {
        let weak = weak.clone();
        // The switch is still changing; a refused save shows the old value.
        glib::idle_add_local_once(move || {
            if let Some(ui) = weak.upgrade() {
                let mut candidate = ui.profile.borrow().clone();
                option.set(&mut candidate.routing, enabled);
                if !ui.save_profile(candidate) {
                    ui.render();
                }
            }
        });
    });
    let weak = Rc::downgrade(&ui);
    ui.preferences.connect_activate(move |_, _| {
        if let Some(ui) = weak.upgrade() {
            ui.open_settings();
        }
    });
    let weak = Rc::downgrade(&ui);
    ui.overview.reapply.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.apply();
        }
    });
    let weak = Rc::downgrade(&ui);
    ui.overview.refresh.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.refresh();
        }
    });
    let refresh = gtk::gio::SimpleAction::new("refresh", None);
    let weak = Rc::downgrade(&ui);
    refresh.connect_activate(move |_, _| {
        if let Some(ui) = weak.upgrade() {
            // Same condition as the button: never during an operation.
            if !ui.controller.session().is_busy() {
                ui.refresh();
            }
        }
    });
    window.add_action(&refresh);
    app.set_accels_for_action("win.refresh", &["F5"]);
    let go = gtk::gio::SimpleAction::new("section", Some(glib::VariantTy::STRING));
    let weak = Rc::downgrade(&ui);
    go.connect_activate(move |_, name| {
        let name = name.and_then(|name| name.get::<String>());
        let section = Shell::SECTIONS
            .into_iter()
            .find(|section| Some(section.name()) == name.as_deref());
        if let (Some(ui), Some(section)) = (weak.upgrade(), section) {
            ui.shell.select(section);
        }
    });
    window.add_action(&go);
    for (index, section) in Shell::SECTIONS.into_iter().enumerate() {
        app.set_accels_for_action(
            &format!("win.section('{}')", section.name()),
            &[&format!("<Alt>{}", index + 1)],
        );
    }
    let weak = Rc::downgrade(&ui);
    ui.overview.set_on_select(Rc::new(move |section| {
        if let Some(ui) = weak.upgrade() {
            ui.shell.select(section);
        }
    }));
    let weak = Rc::downgrade(&ui);
    ui.overview.set_on_use_anyway(Rc::new(move |lane_id| {
        if let Some(ui) = weak.upgrade() {
            ui.use_anyway(lane_id);
        }
    }));
    let weak = Rc::downgrade(&ui);
    ui.shell.stack.connect_visible_child_name_notify(move |_| {
        if let Some(ui) = weak.upgrade() {
            if ui.shell.section() == Section::Events {
                ui.controller.refresh_events(ui.events_page.category());
            }
        }
    });
    let weak = Rc::downgrade(&ui);
    controller.connect_quota_crossed(Rc::new(move |lane_id, crossing| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let names = EventNames::from_profile(&ui.profile.borrow());
        let session = ui.controller.session();
        let next_reset = ui
            .profile
            .borrow()
            .lanes
            .iter()
            .find(|lane| &lane.id == lane_id)
            .and_then(|lane| session.lane_usage(lane))
            .and_then(|lane| lane.quota.as_ref())
            .map(|quota| quota.next_reset);
        drop(session);
        let message = crate::ui::events_page::quota_toast_text(
            lane_id,
            crossing,
            &names,
            next_reset,
            texts.language,
        );
        let Some(window) = ui.window.upgrade() else {
            return;
        };
        if !(window.is_visible() && window.is_active()) {
            if let Some(application) = window.application() {
                let notification =
                    gtk::gio::Notification::new(texts.usage.quota_notification_title);
                notification.set_body(Some(&message));
                #[cfg(test)]
                ui.last_desktop_notice.replace(Some(message));
                // The isolated smoke bus has no notification service. Record the
                // attempted notice in tests without invoking its D-Bus transport.
                if !cfg!(test) {
                    application.send_notification(
                        Some(&format!("quota-{}", lane_id.as_str())),
                        &notification,
                    );
                }
            }
            return;
        }
        let toast = adw::Toast::new(&glib::markup_escape_text(&message));
        toast.set_button_label(Some(texts.usage.detail));
        toast.set_action_name(Some("win.show-lane-detail"));
        toast.set_action_target_value(Some(&lane_id.as_str().to_variant()));
        ui.toast.add_toast(&toast);
    }));
    let show_lane = gtk::gio::SimpleAction::new("show-lane-detail", Some(glib::VariantTy::STRING));
    let weak = Rc::downgrade(&ui);
    show_lane.connect_activate(move |_, parameter| {
        let Some(id) = parameter.and_then(|value| value.get::<String>()) else {
            return;
        };
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let Some(window) = ui.window.upgrade() else {
            return;
        };
        let Some(lane) = ui
            .profile
            .borrow()
            .lanes
            .iter()
            .find(|lane| lane.id.as_str() == id)
            .cloned()
        else {
            return;
        };
        let weak = Rc::downgrade(&ui);
        let edit_id: routelane::domain::LaneId = id.as_str().into();
        let save_ui = weak.clone();
        let save: Rc<dyn Fn(Profile) -> bool> = Rc::new(move |candidate| {
            save_ui
                .upgrade()
                .is_some_and(|ui| ui.save_profile(candidate))
        });
        let edit_save = save.clone();
        let edit = Rc::new(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let Some(window) = ui.window.upgrade() else {
                return;
            };
            crate::ui::connections::open_connection_editor(
                &window,
                texts,
                ui.profile.clone(),
                Some(edit_id.clone()),
                edit_save.clone(),
            );
        });
        crate::ui::lane_detail::open(
            &window,
            texts,
            lane,
            ui.controller.clone(),
            ui.profile.clone(),
            save,
            edit,
        );
    });
    window.add_action(&show_lane);
    // Match usage's thirty-second background cadence. EventRecorded also refreshes immediately.
    let weak = Rc::downgrade(&ui);
    glib::timeout_add_seconds_local(30, move || {
        let Some(ui) = weak.upgrade() else {
            return glib::Continue(false);
        };
        if ui
            .window
            .upgrade()
            .is_some_and(|window| window.is_visible())
            && ui.shell.section() == Section::Events
        {
            ui.controller.refresh_events(ui.events_page.category());
        }
        glib::Continue(true)
    });
    for search in [&ui.rules.search, &ui.applications.search] {
        let weak = Rc::downgrade(&ui);
        search.connect_search_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.filter();
            }
        });
    }
    let search = gtk::gio::SimpleAction::new("search", None);
    let weak = Rc::downgrade(&ui);
    search.connect_activate(move |_, _| {
        if let Some(ui) = weak.upgrade() {
            match ui.shell.section() {
                Section::Applications => {
                    ui.applications.search.grab_focus();
                }
                _ => {
                    ui.shell.select(Section::Rules);
                    ui.rules.search.grab_focus();
                }
            }
        }
    });
    window.add_action(&search);
    app.set_accels_for_action("win.search", &["<Primary>f"]);
    let add = gtk::gio::SimpleAction::new("new", None);
    let weak = Rc::downgrade(&ui);
    add.connect_activate(move |_, _| {
        if let Some(ui) = weak.upgrade() {
            if !ui.editable() {
                return;
            }
            match ui.shell.section() {
                Section::Connections => ui.connections.open_add(),
                Section::Applications => ui.open_application(None),
                Section::Events => {}
                _ => ui.open_rule(None),
            }
        }
    });
    window.add_action(&add);
    app.set_accels_for_action("win.new", &["<Primary>n"]);
    let check = gtk::gio::SimpleAction::new("check-site", None);
    let weak = Rc::downgrade(&ui);
    check.connect_activate(move |_, _| {
        if let Some(ui) = weak.upgrade() {
            ui.open_site_check();
        }
    });
    window.add_action(&check);
    app.set_accels_for_action("win.check-site", &["<Primary>k"]);
    let weak = Rc::downgrade(&ui);
    load_catalog(move |result| {
        if let Some(ui) = weak.upgrade() {
            match result {
                Ok(catalog) => {
                    ui.overview.set_catalog(catalog.clone());
                    *ui.catalog.borrow_mut() = catalog;
                    ui.rendered.borrow_mut().take();
                    ui.render();
                }
                Err(error) => log::warn!("desktop catalog: {error}"),
            }
        }
    });
    ui.controller.poll_usage(&window, None);
    let refresh_usage = gtk::gio::SimpleAction::new("refresh-usage", None);
    let weak = Rc::downgrade(&ui.controller);
    refresh_usage.connect_activate(move |_, _| {
        if let Some(controller) = weak.upgrade() {
            controller.refresh_usage(None);
        }
    });
    window.add_action(&refresh_usage);
    ui.render();
    let live_ui = ui.clone();
    let source = glib::MainContext::ref_thread_default().spawn_local(async move {
        while let Ok(message) = receiver.recv().await {
            live_ui.receive(message);
        }
    });
    let source = Rc::new(RefCell::new(Some(source)));
    window.connect_destroy(move |_| {
        if let Some(source) = source.borrow_mut().take() {
            source.remove();
        }
    });
    let (tray_sender, tray_receiver) =
        glib::MainContext::channel::<TrayCommand>(glib::PRIORITY_DEFAULT);
    let initial_tray =
        TrayPresentation::from_session(&ui.profile.borrow(), &ui.controller.session(), language);
    let tray_available = spawn_tray(tray_sender, initial_tray, tray_update_receiver);
    let weak_window = window.downgrade();
    let weak_ui = Rc::downgrade(&ui);
    let app_quit = app.clone();
    tray_receiver.attach(None, move |command| {
        match command {
            TrayCommand::ShowWindow => {
                if let Some(window) = weak_window.upgrade() {
                    window.present();
                }
            }
            TrayCommand::Routing(action) => {
                if let Some(ui) = weak_ui.upgrade() {
                    ui.route_from_tray(action);
                }
            }
            TrayCommand::Quit => {
                if weak_ui.upgrade().is_some_and(|ui| {
                    !ui.controller.session().is_busy() && !ui.connections.system_primary.is_busy()
                }) {
                    app_quit.quit();
                }
            }
            command => {
                if let Some(ui) = weak_ui.upgrade() {
                    ui.open_from_tray(&command);
                }
            }
        };
        glib::Continue(true)
    });
    let closing_ui = Rc::downgrade(&ui);
    window.connect_close_request(move |window| {
        if closing_ui
            .upgrade()
            .is_some_and(|ui| ui.connections.system_primary.is_busy())
        {
            return glib::signal::Inhibit(true);
        }
        if tray_available.load(Ordering::Relaxed) {
            window.hide();
            glib::signal::Inhibit(true)
        } else {
            glib::signal::Inhibit(false)
        }
    });
    window.present();
    window
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use routelane::health::HealthReport;
    use routelane::ipc::DaemonStatus;

    #[test]
    fn only_enable_routing_is_a_suggested_primary_action() {
        assert!(primary_action_is_suggested(PrimaryAction::EnableRouting));
        for action in [
            PrimaryAction::DisableRouting,
            PrimaryAction::OpenConnections,
            PrimaryAction::OpenRuleDialog,
            PrimaryAction::ReviewDefinitions,
            PrimaryAction::RefreshStatus,
        ] {
            assert!(!primary_action_is_suggested(action), "{action:?}");
        }
    }

    thread_local! {
        pub(super) static LAST_UI: RefCell<Weak<WindowUi>> = const { RefCell::new(Weak::new()) };
    }

    fn status_detail_revealer(ui: &WindowUi) -> gtk::Revealer {
        find_named(ui.shell.root.upcast_ref(), "status-detail-revealer")
            .unwrap()
            .downcast::<gtk::Revealer>()
            .unwrap()
    }

    fn assert_header_status(ui: &WindowUi) {
        let header = ui
            .shell
            .primary
            .ancestor(adw::HeaderBar::static_type())
            .expect("routing action is in the header bar")
            .downcast::<adw::HeaderBar>()
            .unwrap();
        assert!(ui
            .shell
            .primary
            .ancestor(adw::ActionRow::static_type())
            .is_none());
        assert!(find_named(ui.shell.root.upcast_ref(), "routing-primary").is_none());
        assert_eq!(
            header.title_widget().unwrap(),
            ui.shell.status.clone().upcast::<gtk::Widget>()
        );
        assert_eq!(ui.shell.status.title(), "RouteLane");
        assert_eq!(
            ui.shell.status.subtitle(),
            status_copy(&ui.controller.session(), ui.texts).0
        );
        let label = ui
            .shell
            .primary
            .child()
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert!(!label.wraps(), "header action labels do not wrap");
        // The status dot sits in the header and states only the verified tone.
        let indicator = &ui.shell.indicator.area;
        assert!(
            indicator.is_ancestor(&header),
            "status dot is in the header"
        );
        let tone = crate::ui::overview::routing_tone(&ui.controller.session());
        assert_eq!(
            indicator.tooltip_text().as_deref(),
            Some(crate::ui::shell::indicator_description(tone, ui.texts))
        );
        assert_eq!(
            ui.shell.indicator.is_pulsing(),
            tone == crate::ui::overview::Tone::Good
                && indicator.is_mapped()
                && indicator.settings().is_gtk_enable_animations(),
            "only verified healthy routing pulses"
        );
    }

    /// A tray row opens its dialog, and never a second one on top.
    fn assert_tray_shortcuts(window: &adw::ApplicationWindow, texts: Texts) {
        let ui = LAST_UI.with(|ui| ui.borrow().upgrade()).unwrap();
        ui.open_from_tray(&TrayCommand::CheckSite);
        drain();
        let dialog = transient(window);
        assert_eq!(dialog.title().as_deref(), Some(texts.site.window_title));
        ui.open_from_tray(&TrayCommand::AddRule);
        drain();
        assert_eq!(
            transient(window),
            dialog,
            "the open dialog stays the only one"
        );
        escape(&dialog);
        drain();
        ui.open_from_tray(&TrayCommand::AddRule);
        drain();
        let editor = transient(window);
        assert!(find_named(editor.upcast_ref(), "rule-target").is_some());
        escape(&editor);
        drain();
    }

    /// Ask, read the answer, and continue to a rule for the same site.
    fn assert_site_check(
        window: &adw::ApplicationWindow,
        requests: &async_channel::Receiver<UiToDaemon>,
        events: &async_channel::Sender<DaemonToUi>,
        texts: Texts,
    ) {
        use routelane::backend::DestinationExit;
        use routelane::ipc::{DestinationAddress, DestinationReport};
        gtk::prelude::WidgetExt::activate_action(window, "win.check-site", None).unwrap();
        drain();
        let dialog = transient(window);
        let label = |name: &str| {
            find_named(dialog.upcast_ref(), name)
                .unwrap()
                .downcast::<gtk::Label>()
                .unwrap()
        };
        let entry = find_named(dialog.upcast_ref(), "site-check-host")
            .unwrap()
            .downcast::<gtk::Entry>()
            .unwrap();
        let submit = dialog
            .default_widget()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        submit.emit_clicked();
        drain();
        assert_eq!(label("form-feedback").text(), texts.site.invalid);
        assert!(requests.try_recv().is_err());

        entry.set_text("https://Files.Example.org/upload");
        submit.emit_clicked();
        drain();
        assert!(!submit.is_sensitive());
        let Ok(UiToDaemon::Request(request)) = requests.try_recv() else {
            panic!("the dialog asks the daemon");
        };
        assert_eq!(
            request.request,
            DaemonRequest::ExplainDestination {
                host: "files.example.org".into()
            }
        );
        let address = |address: &str| DestinationAddress {
            address: address.parse().unwrap(),
            exit: DestinationExit::System,
            rule_id: None,
            current: true,
        };
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: routelane::ipc::DaemonResponse::success(
                    request.request_id,
                    DaemonResult::Destination(DestinationReport {
                        host: "files.example.org".into(),
                        active: true,
                        addresses: vec![address("192.0.2.1"), address("2001:db8::1")],
                        stopped: Default::default(),
                        dns: [("eth0", "192.0.2.1"), ("wwan0", "198.51.100.1")]
                            .map(|(interface, answer)| routelane::ipc::LaneAnswer {
                                lane_id: interface.into(),
                                interface: interface.into(),
                                addresses: vec![answer.parse().unwrap()],
                            })
                            .into(),
                    }),
                ),
            })
            .unwrap();
        wait_for(|| submit.is_sensitive());
        drain();
        assert_eq!(label("site-check-title").text(), texts.site.title_system);
        assert_eq!(label("site-check-detail").text(), texts.site.no_rule);
        screenshot(&dialog, "site-check.png");
        // The note below the answer never runs into the address card.
        let result = find_named(dialog.upcast_ref(), "site-check-result").unwrap();
        let note = result.next_sibling().unwrap();
        let list = result.last_child().unwrap();
        wait_for(|| list.height() > 0);
        let (_, list_top) = list.translate_coordinates(&dialog, 0.0, 0.0).unwrap();
        let (_, note_top) = note.translate_coordinates(&dialog, 0.0, 0.0).unwrap();
        assert!(list_top + f64::from(list.height()) <= note_top);
        // The answer and its next step fit without scrolling.
        let next = find_named(dialog.upcast_ref(), "site-check-next").unwrap();
        wait_for(|| next.height() > 0);
        let (_, top) = next.translate_coordinates(&dialog, 0.0, 0.0).unwrap();
        assert!(top + f64::from(next.height()) < f64::from(dialog.height()));
        find_named(dialog.upcast_ref(), "site-check-next")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        drain();
        let editor = transient(window);
        let target = find_named(editor.upcast_ref(), "rule-target")
            .unwrap()
            .downcast::<gtk::Entry>()
            .unwrap();
        assert_eq!(target.text(), "files.example.org");
        escape(&editor);
        drain();
        assert!(
            requests.try_recv().is_err(),
            "checking a site changes nothing"
        );
    }

    fn assert_main_menu_and_dialogs(window: &adw::ApplicationWindow, texts: Texts) {
        let menu = find_named(window.upcast_ref(), "main-menu")
            .unwrap()
            .downcast::<gtk::MenuButton>()
            .unwrap();
        assert!(menu.is_primary());
        assert_eq!(menu.icon_name().as_deref(), Some("open-menu-symbolic"));
        assert_eq!(menu.tooltip_text().as_deref(), Some(texts.ux.main_menu));
        let model = menu.menu_model().unwrap();
        assert_eq!(model.n_items(), 4);
        for (index, (label, action)) in [
            (texts.site.menu, "win.check-site"),
            (texts.ux.preferences, "win.preferences"),
            (texts.ux.keyboard_shortcuts, "win.show-help-overlay"),
            (texts.ux.about_routelane, "win.about"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                model
                    .item_attribute_value(index as i32, "label", None)
                    .unwrap()
                    .get::<String>()
                    .as_deref(),
                Some(label)
            );
            assert_eq!(
                model
                    .item_attribute_value(index as i32, "action", None)
                    .unwrap()
                    .get::<String>()
                    .as_deref(),
                Some(action)
            );
        }
        let app = window.application().unwrap();
        for (action, accelerator) in [
            ("win.preferences", "<Primary>comma"),
            ("win.show-help-overlay", "<Primary>question"),
            ("win.check-site", "<Primary>k"),
            ("win.refresh", "F5"),
            ("win.section('rules')", "<Alt>2"),
            ("win.section('events')", "<Alt>5"),
        ] {
            let accelerators = app.accels_for_action(action);
            assert_eq!(accelerators.len(), 1);
            assert_eq!(
                gtk::accelerator_parse(&accelerators[0]),
                gtk::accelerator_parse(accelerator)
            );
        }
        gtk::prelude::WidgetExt::activate_action(window, "win.about", None).unwrap();
        drain();
        let about = transient(window).downcast::<gtk::AboutDialog>().unwrap();
        assert!(about.is_modal());
        assert_eq!(about.program_name().as_deref(), Some("RouteLane"));
        assert_eq!(
            about.version().as_deref(),
            Some(crate::ui::settings::app_version())
        );
        assert_eq!(about.comments().as_deref(), Some(texts.ux.about_comment));
        assert_eq!(about.license_type(), gtk::License::Gpl30Only);
        assert_eq!(about.logo_icon_name().as_deref(), Some(APP_ICON_NAME));
        assert_eq!(
            about.website().as_deref(),
            Some("https://github.com/routelane/routelane")
        );
        about.close();
        drain();
        gtk::prelude::WidgetExt::activate_action(window, "win.show-help-overlay", None).unwrap();
        drain();
        let shortcuts = transient(window)
            .downcast::<gtk::ShortcutsWindow>()
            .unwrap();
        assert_eq!(
            shortcuts.title().as_deref(),
            Some(texts.ux.keyboard_shortcuts)
        );
        fn collect_shortcuts(widget: &gtk::Widget, shortcuts: &mut Vec<(String, String)>) {
            if let Some(shortcut) = widget.downcast_ref::<gtk::ShortcutsShortcut>() {
                shortcuts.push((
                    shortcut.accelerator().unwrap().to_string(),
                    shortcut.title().unwrap().to_string(),
                ));
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                collect_shortcuts(&current, shortcuts);
                child = current.next_sibling();
            }
        }
        let mut entries = vec![];
        collect_shortcuts(
            &find_named(shortcuts.upcast_ref(), "keyboard-shortcuts-section").unwrap(),
            &mut entries,
        );
        assert_eq!(
            entries,
            [
                ("<Primary>f", texts.ux.search),
                ("<Primary>n", texts.ux.shortcut_add),
                ("<Primary>k", texts.site.menu),
                ("F5", texts.ux.refresh),
                ("<Alt>1...5", texts.ux.shortcut_sections),
                ("Escape", texts.ux.shortcut_cancel),
                ("F10", texts.ux.main_menu),
                ("<Primary>comma", texts.ux.preferences),
                ("<Primary>question", texts.ux.keyboard_shortcuts),
            ]
            .map(|(key, title)| (key.to_owned(), title.to_owned()))
        );
        shortcuts.close();
        drain();
    }

    fn find_named(widget: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
        if widget.widget_name().as_str() == name {
            return Some(widget.clone());
        }
        // GTK unparents a collapsed Expander's content from its widget tree.
        if let Some(child) = widget
            .downcast_ref::<gtk::Expander>()
            .and_then(|expander| expander.child())
        {
            if let Some(found) = find_named(&child, name) {
                return Some(found);
            }
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            if let Some(found) = find_named(&current, name) {
                return Some(found);
            }
            child = current.next_sibling();
        }
        None
    }
    /// The first mapped (visible on screen) descendant with this widget name.
    fn find_mapped(widget: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
        if widget.is_mapped() && widget.widget_name() == name {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            if let Some(found) = find_mapped(&current, name) {
                return Some(found);
            }
            child = current.next_sibling();
        }
        None
    }

    /// The widget lies fully inside `window` horizontally and vertically.
    fn fully_inside(widget: &impl IsA<gtk::Widget>, window: &impl IsA<gtk::Widget>) -> bool {
        let window = window.as_ref();
        widget
            .as_ref()
            .compute_bounds(window)
            .is_some_and(|bounds| {
                bounds.x() >= 0.0
                    && bounds.y() >= 0.0
                    && bounds.x() + bounds.width() <= window.width() as f32 + 0.5
                    && bounds.y() + bounds.height() <= window.height() as f32 + 0.5
            })
    }

    fn find_button(widget: &gtk::Widget, label: &str) -> Option<gtk::Button> {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button.label().as_deref() == Some(label) {
                return Some(button.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            if let Some(found) = find_button(&current, label) {
                return Some(found);
            }
            child = current.next_sibling();
        }
        None
    }
    fn drain() {
        let context = glib::MainContext::default();
        for _ in 0..100 {
            if !context.pending() {
                break;
            }
            context.iteration(false);
        }
    }

    fn wait_for(mut ready: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !ready() {
            assert!(
                std::time::Instant::now() < deadline,
                "GTK callback timed out"
            );
            drain();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        drain();
    }
    fn transient(parent: &impl IsA<gtk::Window>) -> gtk::Window {
        gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .find(|w| w.is_visible() && w.transient_for().as_ref() == Some(parent.as_ref()))
            .expect("visible modal")
    }
    fn escape(window: &gtk::Window) {
        let controllers = window.observe_controllers();
        let key = (0..controllers.n_items())
            .filter_map(|i| {
                controllers
                    .item(i)
                    .and_then(|c| c.downcast::<gtk::EventControllerKey>().ok())
            })
            .next()
            .unwrap();
        assert!(key.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gtk::gdk::Key::Escape,
                &0u32,
                &gtk::gdk::ModifierType::empty()
            ]
        ));
        drain();
    }

    #[test]
    #[ignore = "requires display; run bash scripts/run-gtk-smoke.sh"]
    fn gtk_smoke_window_survives_profile_refresh_and_add_dialogs() {
        adw::init().unwrap();
        // Review matrix (screenshots only): ROUTELANE_SMOKE_SCHEME=dark,
        // ROUTELANE_SMOKE_DPI=120 (large text) and ROUTELANE_SMOKE_SIZE=560x600
        // render the same flow in other conditions.
        if std::env::var("ROUTELANE_SMOKE_SCHEME").as_deref() == Ok("dark") {
            adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        }
        // Broadway leaves gtk-xft-dpi unset (-1), which collapses Libadwaita's
        // sp-based clamps (e.g. Preferences) to their minimum width. A desktop
        // session always sets it; GNOME "Large text" is 1.25 x 96 DPI.
        let dpi = std::env::var("ROUTELANE_SMOKE_DPI")
            .ok()
            .and_then(|dpi| dpi.parse::<i32>().ok())
            .unwrap_or(96);
        gtk::Settings::default()
            .unwrap()
            .set_gtk_xft_dpi(dpi * 1024);
        crate::ui::shell::tests::assert_five_sections();
        let temp = tempfile::TempDir::new().unwrap();
        let app = adw::Application::builder()
            .application_id("io.github.routelane.SmokeTest")
            .build();
        app.register(None::<&gtk::gio::Cancellable>).unwrap();
        let (sender, requests) = async_channel::unbounded();
        let (events, receiver) = async_channel::unbounded();
        let window = build_window_with_repository(
            &app,
            sender,
            receiver,
            ConfigRepository::new(temp.path().join("config.json")),
        );
        let canceled = Rc::new(Cell::new(0));
        let confirmed = Rc::new(Cell::new(0));
        let c = canceled.clone();
        let ok = confirmed.clone();
        let texts = routelane::config::Language::Tr.texts();
        confirm_destructive_action_with_label(
            &window,
            texts,
            "Confirmation test",
            "Cancel must be safe",
            texts.delete,
            Rc::new(move || ok.set(ok.get() + 1)),
            Rc::new(move || c.set(c.get() + 1)),
        );
        drain();
        let confirmation = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .find(|w| w.title().as_deref() == Some("Confirmation test"))
            .unwrap();
        assert_confirmation_style(
            &confirmation,
            texts,
            texts.delete,
            "Confirmation test",
            true,
        );
        assert_eq!(
            confirmation
                .default_widget()
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .label()
                .as_deref(),
            Some(texts.cancel)
        );
        confirmation.close();
        drain();
        assert_eq!(
            canceled.get(),
            1,
            "window close must cancel recovery rather than leave it pending"
        );
        assert_eq!(confirmed.get(), 0);
        assert!(find_named(window.upcast_ref(), "routing-primary").is_some());
        assert_eq!(window.default_width(), 900);
        assert_eq!(window.default_height(), 720);
        events
            .try_send(DaemonToUi::ConnectionEstablished { epoch: 1 })
            .unwrap();
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: DaemonStatus {
                    generation: 0,
                    event_sequence: 0,
                    health: HealthReport::inactive(),
                    desired_profile_id: None,
                    applied_profile_id: None,
                    last_error: None,
                    primary: Default::default(),
                },
                profiles: vec![],
            })
            .unwrap();
        drain();
        answer_initial_overview_reads(&requests, &events);
        let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
        assert_header_status(&ui);
        assert!(!status_detail_revealer(&ui).reveals_child());
        assert_eq!(ui.shell.status.subtitle(), texts.routing_inactive);
        assert!(!ui.shell.primary.has_css_class("suggested-action"));
        assert_main_menu_and_dialogs(&window, texts);
        for (section, label) in [
            ("rules", "Kural ekle"),
            ("applications", "Uygulama ekle"),
            ("connections", "Bağlantı ekle"),
        ] {
            let nav = find_named(window.upcast_ref(), section)
                .unwrap()
                .downcast::<gtk::ToggleButton>()
                .unwrap();
            nav.emit_clicked();
            drain();
            screenshot(&window, &format!("empty-{section}.png"));
            let stack = find_named(window.upcast_ref(), "sections")
                .unwrap()
                .downcast::<gtk::Stack>()
                .unwrap();
            let page = stack.visible_child().unwrap();
            let empty = find_named(&page, &format!("{section}-empty-status"))
                .unwrap()
                .downcast::<adw::StatusPage>()
                .unwrap();
            assert!(empty.is_visible());
            wait_for(|| empty.height() > 0);
            assert!(
                empty.height() >= 150,
                "{section}: the empty state is shown whole, not squeezed ({} px)",
                empty.height()
            );
            let button = find_named(&page, &format!("{section}-empty-add"))
                .expect("an empty section offers its next step")
                .downcast::<gtk::Button>()
                .unwrap();
            assert_eq!(button.label().as_deref(), Some(label));
            assert!(button.is_mapped() && button.is_ancestor(&empty));
            assert!(
                !find_named(&page, &format!("{section}-toolbar"))
                    .unwrap()
                    .is_visible(),
                "{section}: nothing to search or list yet"
            );
            if section == "connections" {
                assert!(
                    !find_named(&page, "primary-selector").unwrap().is_mapped(),
                    "primary settings need a connection first"
                );
            }
            assert!(button.is_sensitive());
            button.emit_clicked();
            drain();
            let dialogs = gtk::Window::list_toplevels()
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
                .filter(|dialog| {
                    dialog.is_visible()
                        && dialog.transient_for().as_ref() == Some(window.upcast_ref())
                })
                .collect::<Vec<_>>();
            assert_eq!(dialogs.len(), 1);
            assert!(dialogs[0].is_modal());
            // Like every GNOME form: the title says what is edited, Cancel and
            // Save sit beside it.
            let title = dialogs[0].title().unwrap();
            for action in [texts.cancel, texts.ux.save] {
                let button = find_button(dialogs[0].upcast_ref(), action).unwrap();
                let header = button
                    .ancestor(adw::HeaderBar::static_type())
                    .expect("form actions are in the header bar")
                    .downcast::<adw::HeaderBar>()
                    .unwrap();
                assert!(!header.shows_end_title_buttons());
                assert_eq!(
                    header
                        .title_widget()
                        .unwrap()
                        .downcast::<adw::WindowTitle>()
                        .unwrap()
                        .title(),
                    title
                );
            }
            if section == "rules" {
                let action = find_named(dialogs[0].upcast_ref(), "rule-action")
                    .unwrap()
                    .downcast::<gtk::DropDown>()
                    .unwrap();
                action.set_selected(0);
                let missing = find_named(dialogs[0].upcast_ref(), "lane-missing-note").unwrap();
                let connection = find_named(dialogs[0].upcast_ref(), "rule-connection").unwrap();
                assert!(missing.is_visible());
                assert!(!connection.is_visible());
                action.set_selected(1);
                assert!(
                    !missing.parent().unwrap().is_visible(),
                    "Direct hides the connection box"
                );
                action.set_selected(0);
                assert!(missing.is_visible());
                assert!(!connection.is_visible());
                let target = find_named(dialogs[0].upcast_ref(), "rule-target")
                    .unwrap()
                    .downcast::<gtk::Entry>()
                    .unwrap();
                target.set_text("https://invalid.example/path");
                target
                    .delegate()
                    .unwrap()
                    .emit_by_name::<()>("activate", &[]);
                let feedback = find_named(dialogs[0].upcast_ref(), "form-feedback").unwrap();
                wait_for(|| feedback.is_visible());
                drain();
                let note = find_named(dialogs[0].upcast_ref(), "lane-missing-note").unwrap();
                let fields = note.ancestor(gtk::ScrolledWindow::static_type()).unwrap();
                assert!(
                    fully_inside(&note, &fields),
                    "the form grows for its error instead of clipping its fields"
                );
                assert!(
                    fully_inside(&feedback, &dialogs[0]),
                    "the form error stays visible next to Save"
                );
                let save = find_button(dialogs[0].upcast_ref(), texts.ux.save).unwrap();
                let bounds = save.compute_bounds(&dialogs[0]).unwrap();
                assert!(
                    fully_inside(&save, &dialogs[0])
                        && bounds.y() + bounds.height() + 12.0 <= dialogs[0].height() as f32,
                    "Save stays fully visible, with its margin, when the form shows an error: \
                     bottom {} of {}",
                    bounds.y() + bounds.height(),
                    dialogs[0].height()
                );
                let focus = gtk::prelude::GtkWindowExt::focus(&dialogs[0]).unwrap();
                assert!(
                    focus == target.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&target),
                    "invalid target receives focus"
                );
                assert!(requests.try_recv().is_err());
            } else if section == "connections" {
                let interface = find_named(dialogs[0].upcast_ref(), "connection-interface")
                    .unwrap()
                    .downcast::<gtk::DropDown>()
                    .unwrap();
                let shown = interface
                    .selected_item()
                    .unwrap()
                    .downcast::<gtk::StringObject>()
                    .unwrap();
                assert_eq!(shown.string(), texts.select_interface, "never \"(None)\"");
                find_named(dialogs[0].upcast_ref(), "connection-name")
                    .unwrap()
                    .downcast::<gtk::Entry>()
                    .unwrap()
                    .set_text("Draft only");
                drain();
                assert!(
                    !temp.path().join("config.json").exists(),
                    "editing fields cannot autosave"
                );
            }
            screenshot(&dialogs[0], &format!("editor-{section}.png"));
            for dialog in dialogs {
                escape(&dialog);
            }
            drain();
        }
        assert!(
            requests.try_recv().is_err(),
            "navigation and canceled forms must not mutate routing"
        );
        crate::ui::application_editor::tests::assert_picker_behavior(&window, texts);
        let accepted = Rc::new(RefCell::new(Vec::new()));
        let output = accepted.clone();
        open_rule_editor(
            &window,
            texts,
            Rc::new(RefCell::new(empty_default_profile())),
            None,
            "",
            Rc::new(move |rule| {
                output.borrow_mut().push(rule);
                true
            }),
        );
        drain();
        let rule_dialog = transient(&window);
        find_named(rule_dialog.upcast_ref(), "rule-action")
            .unwrap()
            .downcast::<gtk::DropDown>()
            .unwrap()
            .set_selected(2);
        let entry = find_named(rule_dialog.upcast_ref(), "rule-target")
            .unwrap()
            .downcast::<gtk::Entry>()
            .unwrap();
        entry.set_text("Claude.AI");
        entry
            .delegate()
            .unwrap()
            .emit_by_name::<()>("activate", &[]);
        wait_for(|| !accepted.borrow().is_empty());
        assert_eq!(
            accepted.borrow()[0].target,
            routelane::domain::RuleTarget::Domain("claude.ai".into())
        );
        assert_eq!(accepted.borrow()[0].action, RuleAction::Block);
        assert!(!rule_dialog.is_visible());
        assert!(requests.try_recv().is_err());

        // The real dialog must retain the draft, show actionable feedback and
        // avoid invoking save when a canonical equivalent already exists.
        let mut existing = empty_default_profile();
        existing.rules.push(accepted.borrow()[0].clone());
        let output = accepted.clone();
        open_rule_editor(
            &window,
            texts,
            Rc::new(RefCell::new(existing)),
            None,
            "",
            Rc::new(move |rule| {
                output.borrow_mut().push(rule);
                true
            }),
        );
        drain();
        let dialog = transient(&window);
        find_named(dialog.upcast_ref(), "rule-action")
            .unwrap()
            .downcast::<gtk::DropDown>()
            .unwrap()
            .set_selected(2);
        let entry = find_named(dialog.upcast_ref(), "rule-target")
            .unwrap()
            .downcast::<gtk::Entry>()
            .unwrap();
        entry.set_text("CLAUDE.AI.");
        dialog
            .default_widget()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        drain();
        let feedback = find_named(dialog.upcast_ref(), "form-feedback")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert!(feedback.is_visible());
        assert_eq!(feedback.text(), texts.ux.duplicate_rule);
        assert_eq!(accepted.borrow().len(), 1);
        assert!(dialog.is_visible());
        entry.set_text("10.65.201.25/24");
        dialog
            .default_widget()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        wait_for(|| accepted.borrow().len() == 2);
        assert_eq!(
            accepted.borrow()[1].target,
            routelane::domain::RuleTarget::Cidr("10.65.201.0/24".parse().unwrap())
        );
        assert!(!dialog.is_visible());
        assert!(requests.try_recv().is_err());
        assert_site_check(&window, &requests, &events, texts);
        assert_tray_shortcuts(&window, texts);
        let sample = Rule {
            id: "plain-label".into(),
            enabled: true,
            priority: 10,
            source: RuleSource::Any,
            target: routelane::domain::RuleTarget::Any,
            action: RuleAction::Block,
        };
        let row = create_compact_rule_row(
            &sample,
            "Browser <Work> & Home",
            "VPN & fallback",
            texts,
            Rc::new(|_, _| {}),
            vec![],
        );
        assert_eq!(
            row.row.title().as_str(),
            "Browser &lt;Work&gt; &amp; Home",
            "untrusted display names are escaped for the GTK 1.1 markup API"
        );
        let mut populated = empty_default_profile();
        for index in 0..40 {
            populated.rules.push(Rule {
                id: format!("rule-{index}").as_str().into(),
                enabled: true,
                priority: index * 10,
                source: RuleSource::Any,
                target: routelane::domain::RuleTarget::Domain(format!("host{index}.example")),
                action: RuleAction::Block,
            });
        }
        let status = DaemonStatus {
            generation: 0,
            event_sequence: 0,
            health: HealthReport::inactive(),
            desired_profile_id: None,
            applied_profile_id: None,
            last_error: None,
            primary: Default::default(),
        };
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: status.clone(),
                profiles: vec![populated.clone()],
            })
            .unwrap();
        drain();
        find_named(window.upcast_ref(), "rules")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .emit_clicked();
        drain();
        let first = find_named(window.upcast_ref(), "rule-rule-0").unwrap();
        let switch = find_named(&first, "rule-enable").unwrap();
        switch.grab_focus();
        drain();
        // The page root holds the fixed header and the list's own scroller.
        let root = first
            .ancestor(gtk::ScrolledWindow::static_type())
            .unwrap()
            .parent()
            .unwrap();
        let query = find_named(window.upcast_ref(), "rules-search")
            .unwrap()
            .downcast::<gtk::SearchEntry>()
            .unwrap();
        query.set_text("host");
        query.emit_by_name::<()>("search-changed", &[]);
        let scroll = find_named(&root, "list-scroll")
            .unwrap()
            .downcast::<gtk::ScrolledWindow>()
            .unwrap();
        wait_for(|| scroll.vadjustment().upper() > scroll.vadjustment().page_size());
        for fixed in [
            query.clone().upcast::<gtk::Widget>(),
            find_button(
                &root.ancestor(gtk::Stack::static_type()).unwrap(),
                texts.add_rule,
            )
            .unwrap()
            .upcast(),
        ] {
            assert!(
                !fixed.is_ancestor(&scroll),
                "the add button and search stay fixed above the scrolling list"
            );
        }
        scroll.vadjustment().set_value(120.0);
        let page_state = crate::ui::list_page::ListViewState::capture(&root);
        assert_eq!(page_state.focused_rule, Some("rule-0".into()));
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: status.clone(),
                profiles: vec![populated.clone()],
            })
            .unwrap();
        drain();
        assert_eq!(
            find_named(window.upcast_ref(), "rule-rule-0").unwrap(),
            first,
            "health refresh must preserve row identity"
        );
        assert_eq!(query.text().as_str(), "host");
        assert_eq!(scroll.vadjustment().value(), page_state.scroll);
        let add = find_button(&root, texts.add_rule).unwrap();
        assert_eq!(
            add.parent(),
            query.parent(),
            "search and add share one line"
        );
        query.set_text("host39");
        query.emit_by_name::<()>("search-changed", &[]);
        drain();
        assert!(!first.is_visible());
        assert!(add.is_ancestor(&root.first_child().unwrap()));
        query.set_text("host");
        query.emit_by_name::<()>("search-changed", &[]);
        switch.grab_focus();
        drain();
        populated.rules.remove(0);
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status,
                profiles: vec![populated],
            })
            .unwrap();
        drain();
        let focused = gtk::prelude::GtkWindowExt::focus(&window).unwrap();
        assert!(
            focused.ancestor(adw::ActionRow::static_type()).is_some(),
            "deleted row must focus a surviving neighbor"
        );
        assert_eq!(query.text().as_str(), "host");
        gtk::prelude::WidgetExt::activate_action(&window, "win.search", None).unwrap();
        drain();
        let focus = gtk::prelude::GtkWindowExt::focus(&window).unwrap();
        assert!(focus == query.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&query));
        screenshot(&window, "rules-list.png");
        // Alt+4 and Alt+2 move between sections, and the tab bar follows.
        for section in ["connections", "rules"] {
            gtk::prelude::WidgetExt::activate_action(
                &window,
                "win.section",
                Some(&section.to_variant()),
            )
            .unwrap();
            drain();
            for name in ["overview", "rules", "applications", "connections", "events"] {
                let tab = find_named(
                    &find_named(window.upcast_ref(), "navigation-full").unwrap(),
                    name,
                )
                .unwrap()
                .downcast::<gtk::ToggleButton>()
                .unwrap();
                assert_eq!(tab.is_active(), name == section, "{name} after {section}");
            }
        }
        // The whole row opens its editor; the menu is not the only way.
        let rule = find_named(window.upcast_ref(), "rule-rule-5")
            .unwrap()
            .downcast::<adw::ActionRow>()
            .unwrap();
        assert!(rule.is_activatable());
        rule.emit_by_name::<()>("activated", &[]);
        drain();
        let editor = transient(&window);
        assert_eq!(editor.title().as_deref(), Some(texts.ux.edit_rule));
        assert_eq!(
            find_named(editor.upcast_ref(), "rule-target")
                .unwrap()
                .downcast::<gtk::Entry>()
                .unwrap()
                .text(),
            "host5.example"
        );
        escape(&editor);
        gtk::prelude::WidgetExt::activate_action(&window, "win.new", None).unwrap();
        drain();
        escape(&transient(&window));
        assert!(requests.try_recv().is_err());

        gtk::prelude::WidgetExt::activate_action(&window, "win.preferences", None).unwrap();
        drain();
        let preferences = transient(&window);
        screenshot(&preferences, "preferences.png");
        let version = find_named(preferences.upcast_ref(), "app-version")
            .expect("Preferences shows the application version")
            .downcast::<adw::ActionRow>()
            .unwrap();
        assert_eq!(
            version.subtitle().as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        let language = find_named(preferences.upcast_ref(), "language-choice")
            .unwrap()
            .downcast::<adw::ComboRow>()
            .unwrap();
        language.set_selected(1);
        drain();
        assert_eq!(
            language.selected(),
            0,
            "the choice remains unchanged until confirmation"
        );
        escape(&transient(&preferences));
        preferences.close();
        drain();
        // The title-bar close button (close-request) must close Preferences
        // every time, also after it was opened again.
        for attempt in 1..=2 {
            gtk::prelude::WidgetExt::activate_action(&window, "win.preferences", None).unwrap();
            drain();
            let reopened = transient(&window);
            assert!(reopened.is_visible(), "preferences open, attempt {attempt}");
            reopened.close();
            drain();
            assert!(
                !reopened.is_visible(),
                "the close button closes preferences, attempt {attempt}"
            );
        }
        assert!(
            !temp.path().join("config.json").exists(),
            "language cancellation must not persist"
        );
        assert!(requests.try_recv().is_err());

        let mut app_profile = empty_default_profile();
        app_profile.lanes.push(routelane::domain::Lane {
            id: "vpn".into(),
            name: "VPN".into(),
            interface: "tun0".into(),
            fallback_lane: None,
            failure_policy: routelane::domain::LaneFailurePolicy::Block,
        });
        app_profile.rules.push(Rule {
            id: "browser".into(),
            enabled: true,
            priority: 10,
            source: RuleSource::Application(routelane::domain::ApplicationSelector {
                desktop_id: None,
                executable_path: "/usr/bin/browser".into(),
                include_children: true,
                launch: None,
            }),
            target: routelane::domain::RuleTarget::Any,
            action: RuleAction::Route("vpn".into()),
        });
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: DaemonStatus {
                    generation: 0,
                    event_sequence: 0,
                    health: HealthReport::inactive(),
                    desired_profile_id: None,
                    applied_profile_id: None,
                    last_error: None,
                    primary: Default::default(),
                },
                profiles: vec![app_profile.clone()],
            })
            .unwrap();
        drain();
        find_named(window.upcast_ref(), "applications")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .emit_clicked();
        drain();
        let row = find_named(window.upcast_ref(), "rule-browser").unwrap();
        let launch = find_named(&row, "rule-launch")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        let menu = find_named(&row, "rule-menu")
            .unwrap()
            .downcast::<gtk::MenuButton>()
            .unwrap();
        assert!(!launch.is_sensitive());
        assert!(!crate::ui::form::menu_action(&menu, texts.ux.adopt_confirm)
            .unwrap()
            .is_sensitive());
        let primary = find_named(window.upcast_ref(), "routing-primary")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        assert!(primary.has_css_class("suggested-action"));
        primary.emit_clicked();
        primary.emit_clicked();
        let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
        assert_header_status(&ui);
        assert!(status_detail_revealer(&ui).reveals_child());
        assert_eq!(
            find_named(ui.shell.root.upcast_ref(), "status-detail")
                .unwrap()
                .downcast::<gtk::Label>()
                .unwrap()
                .text(),
            texts.ux.auth_possible
        );
        // A read-only preview always comes first, and only once.
        let preview = next_request(&requests);
        assert!(matches!(preview.request, DaemonRequest::PreviewProfile(_)));
        assert!(
            requests.try_recv().is_err(),
            "double activation previews once"
        );
        reply_preview(&events, 1, &preview, vec![]);
        let apply = next_request(&requests);
        assert!(matches!(
            apply.request,
            DaemonRequest::ApplyPreviewed { .. }
        ));
        assert!(
            requests.try_recv().is_err(),
            "double activation submits once"
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: routelane::ipc::DaemonResponse::success(
                    apply.request_id,
                    DaemonResult::Applied(routelane::ipc::ApplyProfileResult {
                        generation: 1,
                        plan_hash: routelane::backend::KernelPlan {
                            unmatched_traffic: routelane::domain::UnmatchedTraffic::UsePrimary,
                            primary: Default::default(),
                            local_networks: vec![],
                            local_addresses: vec![],
                            generation: 1,
                            profile_id: app_profile.id.clone(),
                            lanes: vec![],
                            rules: vec![],
                            stopped: vec![],
                        }
                        .content_hash(),
                    }),
                ),
            })
            .unwrap();
        drain();
        while requests.try_recv().is_ok() {}
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: DaemonStatus {
                    generation: 1,
                    event_sequence: 1,
                    health: HealthReport::inactive(),
                    desired_profile_id: Some(app_profile.id.clone()),
                    applied_profile_id: Some(app_profile.id.clone()),
                    last_error: None,
                    primary: Default::default(),
                },
                profiles: vec![app_profile],
            })
            .unwrap();
        drain();
        assert!(launch.is_sensitive());
        assert_eq!(
            launch.label().as_deref(),
            Some(texts.ux.launch_neutral),
            "unavailable lane must not claim verified interface use"
        );
        assert!(
            crate::ui::form::menu_action(&menu, texts.ux.adopt_confirm)
                .unwrap()
                .is_sensitive(),
            "menu eligibility must refresh without recreating the row"
        );
        crate::ui::form::menu_action(&menu, texts.ux.adopt_confirm)
            .unwrap()
            .emit_clicked();
        drain();
        escape(&transient(&window));
        assert!(requests.try_recv().is_err(), "cancel adoption is read-only");
        launch.emit_clicked();
        launch.emit_clicked();
        drain();
        assert!(matches!(
            requests.try_recv().unwrap(),
            UiToDaemon::Request(crate::models::UiRequest {
                request: DaemonRequest::LaunchApplication { .. },
                ..
            })
        ));
        assert!(requests.try_recv().is_err(), "double launch submits once");
        let settings = gtk::Settings::default().unwrap();
        let original_font = settings.gtk_font_name();
        // This check defines its own text scale (Sans 22 = 200 %), so it runs
        // at the standard 96 DPI even inside the large-text screenshot matrix.
        let original_dpi = settings.gtk_xft_dpi();
        settings.set_gtk_xft_dpi(96 * 1024);
        settings.set_gtk_font_name(Some("Sans 22"));
        for language in [
            routelane::config::Language::Tr,
            routelane::config::Language::En,
        ] {
            let shell = Shell::new(language.texts());
            let overview = Overview::new(language.texts());
            let mut long_profile = empty_default_profile();
            long_profile.lanes.push(routelane::domain::Lane {
                id: "long".into(),
                name: "VeryLongConnectionNameWithoutWhitespace".repeat(3),
                interface: "tun0".into(),
                fallback_lane: None,
                failure_policy: routelane::domain::LaneFailurePolicy::Block,
            });
            overview.update(&long_profile, &UiSession::new(long_profile.clone(), true));
            shell.add_page(Section::Overview, &overview.root);
            let list = ListPage::new(language.texts(), Section::Applications);
            let long_title = "VeryLongBrowserApplicationNameWithoutWhitespace".repeat(3);
            let row = create_compact_application_row(
                &sample,
                (&long_title, "application-x-executable-symbolic"),
                &long_profile.lanes[0].name,
                language.texts(),
                Rc::new(|_, _| {}),
                Rc::new(|| {}),
                vec![],
            );
            list.group.add(&row.row);
            shell.add_fixed_page(Section::Applications, &list.root);
            shell.select(Section::Applications);
            shell.set_status(
                language.texts().routing_active,
                language.texts().routing_active,
            );
            shell.primary.set_label(language.texts().dashboard.disable);
            assert!(
                shell.root.measure(gtk::Orientation::Horizontal, -1).0 <= 536,
                "200% text must not force a wide window"
            );
            let header = adw::HeaderBar::new();
            header.set_title_widget(Some(&shell.status));
            header.pack_start(&shell.primary);
            let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
            body.append(&header);
            body.append(&shell.root);
            let preview = adw::Window::builder()
                .default_width(560)
                .default_height(600)
                .content(&body)
                .build();
            preview.present();
            wait_for(|| shell.root.width() > 0);
            assert!(
                shell.root.height() <= 600,
                "compact layout must fit vertically: {}",
                shell.root.height()
            );
            assert!(shell.root.width() <= 560);
            assert!(
                preview.width() <= 560 && preview.height() <= 600,
                "the header and content fit the large-text window: {} × {}",
                preview.width(),
                preview.height()
            );
            assert!(shell.primary.is_mapped());
            shell.select(Section::Overview);
            drain();
            assert!(shell.root.width() <= 560 && shell.root.height() <= 600);
            preview.set_default_size(900, 720);
            drain();
            preview.destroy();
        }
        settings.set_gtk_font_name(original_font.as_deref());
        settings.set_gtk_xft_dpi(original_dpi);
        window.destroy();
        drain();
        assert_saved_edits_survive_reopening(&app);
        assert_rule_dns_needs_the_local_resolver();
        assert_site_options_are_opt_in(&app);
        assert_primary_selection_is_confirmed_cancel_safe_and_reopens(&app, texts);
        for language in [
            routelane::config::Language::Tr,
            routelane::config::Language::En,
        ] {
            assert_routing_scope_and_activation_preview(&app, language);
            assert_usage_screens(&app, language);
            assert_overview_and_events(&app, language);
            crate::ui::system_primary::tests::gtk_contract(&app, language.texts());
        }
    }

    fn next_request(requests: &Receiver<UiToDaemon>) -> crate::models::UiRequest {
        wait_for(|| !requests.is_empty());
        match requests.try_recv().unwrap() {
            UiToDaemon::Request(request) => request,
            _ => panic!("a daemon request was expected"),
        }
    }

    fn answer_initial_overview_reads(requests: &Receiver<UiToDaemon>, events: &Sender<DaemonToUi>) {
        answer_overview_reads(requests, events, 1);
    }

    fn answer_overview_reads(
        requests: &Receiver<UiToDaemon>,
        events: &Sender<DaemonToUi>,
        epoch: u64,
    ) {
        use routelane::{
            ipc::DaemonResponse,
            usage::{events::EventCategory, service::UsageReport},
        };
        for expected in [
            DaemonRequest::GetUsage { fast_lane: None },
            DaemonRequest::ListEvents {
                category: EventCategory::All,
            },
        ] {
            let read = next_request(requests);
            assert_eq!(read.request, expected);
            let result = match expected {
                DaemonRequest::GetUsage { .. } => {
                    DaemonResult::Usage(UsageReport { lanes: vec![] })
                }
                _ => DaemonResult::Events(vec![]),
            };
            events
                .try_send(DaemonToUi::Response {
                    epoch,
                    response: DaemonResponse::success(read.request_id, result),
                })
                .unwrap();
        }
        drain();
    }

    fn reply_preview(
        events: &Sender<DaemonToUi>,
        epoch: u64,
        request: &crate::models::UiRequest,
        warnings: Vec<routelane::backend::RoutingWarning>,
    ) {
        let DaemonRequest::PreviewProfile(profile) = &request.request else {
            panic!("a preview was expected");
        };
        events
            .try_send(DaemonToUi::Response {
                epoch,
                response: routelane::ipc::DaemonResponse::success(
                    request.request_id.clone(),
                    DaemonResult::Preview(routelane::backend::RoutingPreview {
                        policy_hash: routelane::backend::policy_hash(
                            profile,
                            &routelane::backend::ResolutionSnapshot::empty(),
                        ),
                        warnings,
                    }),
                ),
            })
            .unwrap();
        drain();
    }

    /// Writes a PNG of `widget` when ROUTELANE_SMOKE_SHOTS names a directory.
    pub(crate) fn screenshot(widget: &impl IsA<gtk::Widget>, name: &str) {
        let Some(directory) = std::env::var_os("ROUTELANE_SMOKE_SHOTS") else {
            return;
        };
        let widget = widget.as_ref();
        let resized = std::env::var("ROUTELANE_SMOKE_SIZE")
            .ok()
            .and_then(|size| {
                let (w, h) = size.split_once('x')?;
                Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?))
            })
            .and_then(|(w, h)| {
                let window = widget.downcast_ref::<gtk::Window>()?;
                let previous = window.default_size();
                window.set_default_size(w, h);
                for _ in 0..30 {
                    drain();
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Some((window.clone(), previous))
            });
        wait_for(|| widget.width() > 0 && widget.height() > 0);
        // No client drives frames here, so a theme transition would stay at its
        // previous state; without animations the current state is drawn.
        let settings = widget.settings();
        let animations = settings.is_gtk_enable_animations();
        settings.set_gtk_enable_animations(false);
        for _ in 0..10 {
            drain();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let paintable = gtk::WidgetPaintable::new(Some(widget));
        // The paintable has content only after the widget drew a frame.
        let mut node = None;
        for _ in 0..200 {
            let snapshot = gtk::Snapshot::new();
            paintable.snapshot(&snapshot, widget.width() as f64, widget.height() as f64);
            node = snapshot.to_node();
            if node.is_some() {
                break;
            }
            widget.queue_draw();
            drain();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let Some(node) = node else {
            settings.set_gtk_enable_animations(animations);
            eprintln!("screenshot {name}: NOT CAPTURED (no rendered frame)");
            return;
        };
        let renderer = widget.native().expect("a native surface").renderer();
        let texture = renderer.render_texture(&node, None);
        texture
            .save_to_png(std::path::Path::new(&directory).join(name))
            .unwrap();
        settings.set_gtk_enable_animations(animations);
        if let Some((window, (w, h))) = resized {
            window.set_default_size(w, h);
            drain();
        }
    }

    fn assert_confirmation_style(
        dialog: &gtk::Window,
        texts: Texts,
        label: &str,
        heading: &str,
        destructive: bool,
    ) {
        let button = find_button(dialog.upcast_ref(), label).unwrap();
        assert_eq!(button.has_css_class("destructive-action"), destructive);
        assert_eq!(button.has_css_class("suggested-action"), !destructive);
        let title = find_named(dialog.upcast_ref(), "confirm-heading")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert_eq!(title.text(), heading);
        assert!(title.has_css_class("heading"));
        assert_eq!(dialog.title().as_deref(), Some(heading));
        let cancel = find_button(dialog.upcast_ref(), texts.cancel).unwrap();
        assert_eq!(
            dialog.default_widget().unwrap(),
            cancel.upcast::<gtk::Widget>()
        );
    }

    fn visible_dialog(window: &adw::ApplicationWindow) -> Option<gtk::Window> {
        gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|dialog| {
                dialog.is_visible() && dialog.transient_for().as_ref() == Some(window.upcast_ref())
            })
    }

    fn assert_overview_and_events(app: &adw::Application, language: routelane::config::Language) {
        use routelane::{
            domain::{Lane, LaneFailurePolicy, RuleTarget},
            ipc::{DaemonEvent, DaemonResponse},
            usage::{
                events::{EventCategory, EventKind, UsageEvent},
                quota::LaneQuota,
                service::{LaneUsage, QuotaStatus, UsageReport},
                store::QuotaCrossing,
                LocalDate, UsageTotals,
            },
        };
        fn row_count(widget: &gtk::Widget, name: &str) -> usize {
            let list = find_named(widget, name)
                .unwrap()
                .downcast::<gtk::ListBox>()
                .unwrap();
            let mut count = 0;
            let mut child = list.first_child();
            while let Some(row) = child {
                count += 1;
                child = row.next_sibling();
            }
            count
        }
        fn has_text(widget: &gtk::Widget, text: &str) -> bool {
            if widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|label| label.text() == text)
            {
                return true;
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                if has_text(&current, text) {
                    return true;
                }
                child = current.next_sibling();
            }
            false
        }
        let texts = language.texts();
        let tr = language == routelane::config::Language::Tr;
        let tag = if tr { "tr" } else { "en" };
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("config.json");
        let mut profile = empty_default_profile();
        profile.lanes = [("ethernet", "Ethernet", "eth0"), ("vinn", "VINN", "usb0")]
            .into_iter()
            .map(|(id, name, interface)| Lane {
                id: id.into(),
                name: name.into(),
                interface: interface.into(),
                fallback_lane: None,
                failure_policy: LaneFailurePolicy::Block,
            })
            .collect();
        profile.rules.push(Rule {
            id: "chat".into(),
            enabled: true,
            priority: 10,
            source: RuleSource::Any,
            target: RuleTarget::Domain("chatgpt.com".into()),
            action: RuleAction::Route("vinn".into()),
        });
        ConfigRepository::new(&path)
            .save(&ConfigV4 {
                language,
                profiles: vec![profile],
                ..Default::default()
            })
            .unwrap();
        // Exercise applied and saved-unapplied layouts independently of the IPC fixture below.
        let mut summary_profile = ConfigRepository::new(&path)
            .load()
            .unwrap()
            .profiles
            .remove(0);
        let summary_session = crate::ui::overview::tests::applied_session(&summary_profile);
        let summary = Overview::new(texts);
        summary.update(&summary_profile, &summary_session);
        let summary_root = summary.root.upcast_ref::<gtk::Widget>();
        assert!(!find_named(summary_root, "overview-attention")
            .unwrap()
            .is_visible());
        if std::env::var_os("ROUTELANE_SMOKE_SHOTS").is_some() {
            // The applied, healthy state, captured on its own surface.
            let preview = adw::Window::builder()
                .title("RouteLane")
                .default_width(900)
                .default_height(720)
                .content(&summary.root)
                .build();
            preview.present();
            screenshot(&preview, &format!("overview-active-{tag}.png"));
            preview.set_content(None::<&gtk::Widget>);
            preview.destroy();
            drain();
        }
        summary.set_system_attention(Some(texts.system_primary.mismatch));
        summary.update(&summary_profile, &summary_session);
        assert!(
            find_named(summary_root, "overview-attention")
                .unwrap()
                .is_visible(),
            "a system-exit mismatch is visible even with a healthy managed plan"
        );
        summary.set_system_attention(None);
        summary.update(&summary_profile, &summary_session);
        assert!(!find_named(summary_root, "overview-attention")
            .unwrap()
            .is_visible());
        assert_eq!(
            find_named(summary_root, "overview-ipv6")
                .unwrap()
                .downcast::<adw::ActionRow>()
                .unwrap()
                .subtitle()
                .as_deref(),
            Some(texts.primary.blocked)
        );
        summary_profile.routing.unmatched_traffic = routelane::domain::UnmatchedTraffic::UsePrimary;
        summary.update(&summary_profile, &summary_session);
        assert!(find_named(summary_root, "overview-attention")
            .unwrap()
            .is_visible());
        assert!(summary.reapply.is_visible());
        assert!(find_named(summary_root, "overview-saved-unapplied")
            .unwrap()
            .is_visible());
        let applied = find_named(summary_root, "overview-applied-scope")
            .unwrap()
            .downcast::<adw::ActionRow>()
            .unwrap();
        assert!(applied
            .subtitle()
            .unwrap()
            .contains(texts.ux.saved_unapplied));
        assert!(applied.subtitle().unwrap().contains(scope_line(
            routelane::domain::UnmatchedTraffic::PreserveSystem,
            texts.primary
        )));
        let before = std::fs::read(&path).unwrap();
        let (sender, requests) = async_channel::unbounded();
        let (events, receiver) = async_channel::unbounded();
        let window =
            build_window_with_repository(app, sender, receiver, ConfigRepository::new(&path));
        events
            .try_send(DaemonToUi::ConnectionEstablished { epoch: 1 })
            .unwrap();
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: DaemonStatus {
                    generation: 0,
                    event_sequence: 0,
                    health: HealthReport::inactive(),
                    desired_profile_id: None,
                    applied_profile_id: None,
                    last_error: None,
                    primary: Default::default(),
                },
                profiles: vec![],
            })
            .unwrap();
        drain();
        let read = next_request(&requests);
        assert_eq!(read.request, DaemonRequest::GetUsage { fast_lane: None });
        let quota = QuotaStatus {
            settings: LaneQuota {
                enabled: true,
                limit_bytes: 20_000_000_000,
                reset_day: 1,
                warn_percent: 80,
                stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                use_anyway: None,
            },
            period_start: LocalDate::parse("2026-11-01").unwrap(),
            next_reset: LocalDate::parse("2026-12-01").unwrap(),
            used_bytes: 16_000_000_000,
            measured: UsageTotals {
                rx: 15_000_000_000,
                tx: 1_000_000_000,
            },
        };
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    read.request_id,
                    DaemonResult::Usage(UsageReport {
                        lanes: [("ethernet", None), ("vinn", Some(quota))]
                            .into_iter()
                            .map(|(id, quota)| LaneUsage {
                                lane_id: id.into(),
                                interface: if id == "ethernet" { "eth0" } else { "usb0" }.into(),
                                available: true,
                                today: UsageTotals::default(),
                                quota,
                                daily: (4..=10)
                                    .map(|day| {
                                        (
                                            LocalDate::parse(&format!("2026-11-{day:02}")).unwrap(),
                                            UsageTotals {
                                                rx: day as u64 * 310_000_000,
                                                tx: day as u64 * 42_000_000,
                                            },
                                        )
                                    })
                                    .collect(),
                                rate: None,
                                recent_rates: vec![],
                            })
                            .collect(),
                    }),
                ),
            })
            .unwrap();
        let read = next_request(&requests);
        assert_eq!(
            read.request,
            DaemonRequest::ListEvents {
                category: EventCategory::All
            }
        );
        let history_status = find_named(window.upcast_ref(), "events-empty-status")
            .unwrap()
            .downcast::<adw::StatusPage>()
            .unwrap();
        assert!(history_status.is_visible());
        assert_ne!(history_status.title(), texts.ux.no_events_title);
        let loading = history_status.title();
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::failure(
                    read.request_id,
                    routelane::ipc::IpcError::new("IPC_TIMEOUT", "timeout"),
                ),
            })
            .unwrap();
        drain();
        assert!(history_status.is_visible());
        assert_ne!(history_status.title(), loading);
        assert_ne!(history_status.title(), texts.ux.no_events_title);
        let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
        assert!(ui.controller.session().usage_error().is_none());
        ui.controller.refresh_events(EventCategory::All);
        let read = next_request(&requests);
        assert_eq!(history_status.title(), loading);
        let at = crate::ui::events_page::now_unix_ms();
        let history: Vec<_> = vec![
            EventKind::ApplyFailed {
                code: "DAEMON_RECONCILIATION_FAILED".into(),
                message: "failure".into(),
                rolled_back: Some(true),
            },
            EventKind::QuotaWarning {
                lane_id: "vinn".into(),
                used: 16_000_000_000,
                limit: 20_000_000_000,
            },
            EventKind::Failover {
                from: Some("ethernet".into()),
                to: "vinn".into(),
                families: vec!["IPv4".into(), "IPv6".into()],
            },
            EventKind::Failback {
                to: "ethernet".into(),
                backup_seconds: 420,
                backup_bytes: Some(410_000_000),
            },
            EventKind::RuleApplied {
                rule_id: "chat".into(),
            },
        ]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| UsageEvent {
            at_unix_ms: at - i as i64 * 60_000,
            kind,
        })
        .collect();
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    read.request_id,
                    DaemonResult::Events(history.clone()),
                ),
            })
            .unwrap();
        wait_for(|| row_count(window.upcast_ref(), "events-list") == 5);
        // A subsequent recorded event independently refreshes the current category.
        events
            .try_send(DaemonToUi::Event {
                epoch: 1,
                event: DaemonEvent::EventRecorded { sequence: 1 },
            })
            .unwrap();
        let read = next_request(&requests);
        assert_eq!(
            read.request,
            DaemonRequest::ListEvents {
                category: EventCategory::All
            }
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    read.request_id,
                    DaemonResult::Events(history.clone()),
                ),
            })
            .unwrap();
        drain();
        let stack = find_named(window.upcast_ref(), "sections")
            .unwrap()
            .downcast::<gtk::Stack>()
            .unwrap();
        let overview = stack.child_by_name("overview").unwrap();
        assert!(!has_text(&overview, texts.usage.usage_overview));
        assert!(!has_text(&overview, texts.usage.recent_events));
        for name in [
            "overview-events",
            "events-open",
            "overview-counts",
            "overview-usage",
            "overview-shortcuts",
        ] {
            assert!(find_named(&overview, name).is_none());
        }
        let details = find_named(&overview, "overview-routing-details")
            .unwrap()
            .downcast::<adw::ExpanderRow>()
            .unwrap();
        assert!(!details.is_expanded(), "technical rows start collapsed");
        let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
        ui.render();
        ui.route_from_tray(crate::ui::tray::TrayRoutingAction::Disable);
        assert!(
            requests.try_recv().is_err(),
            "stale tray deactivation cannot change an inactive profile"
        );
        assert!(find_named(&overview, "overview-traffic").is_some());
        for name in [
            "overview-ipv4",
            "overview-ipv6",
            "overview-saved-scope",
            "overview-applied-scope",
        ] {
            assert!(find_named(&overview, name).is_some());
        }
        screenshot(&window, &format!("overview-{tag}.png"));
        // Design A: each connection has one summary row that opens Connections.
        let lane_row = find_named(&overview, "overview-lane-ethernet")
            .expect("overview lists each connection")
            .downcast::<adw::ActionRow>()
            .unwrap();
        lane_row.emit_by_name::<()>("activated", &[]);
        drain();
        assert_eq!(stack.visible_child_name().as_deref(), Some("connections"));
        ui.shell.select(Section::Overview);
        drain();
        assert_header_status(&ui);
        assert_main_menu_and_dialogs(&window, texts);
        // Broadway has no browser client to acknowledge a resize of a mapped
        // window. Exercise the same widgets in a fresh, initially narrow surface.
        let narrow_shell = Shell::new(texts);
        for _ in 0..3 {
            use crate::ui::overview::Tone;
            narrow_shell
                .indicator
                .set_state(Tone::Good, texts.status_healthy);
            assert!(
                !narrow_shell.indicator.is_pulsing(),
                "no hidden frame callbacks"
            );
            narrow_shell
                .indicator
                .set_state(Tone::Inactive, texts.routing_inactive);
        }
        let narrow_overview = Overview::new(texts);
        narrow_overview.update(&ui.profile.borrow(), &ui.controller.session());
        narrow_shell.add_page(Section::Overview, &narrow_overview.root);
        narrow_shell.set_status(texts.routing_inactive, texts.routing_inactive);
        narrow_shell.primary.set_label(texts.dashboard.enable);
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&narrow_shell.status));
        header.pack_start(&narrow_shell.indicator.area);
        header.pack_start(&narrow_shell.primary);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&header);
        body.append(&narrow_shell.root);
        let narrow = adw::Window::builder()
            .title("RouteLane")
            .default_width(420)
            .default_height(760)
            .content(&body)
            .build();
        narrow.present();
        wait_for(|| narrow.width() > 0);
        assert!(
            narrow.width() <= 420 && narrow_overview.root.width() <= 420,
            "overview fits a narrow window"
        );
        drain();
        {
            // Healthy routing pulses green; switching away stops the pulse.
            use crate::ui::overview::Tone;
            narrow_shell
                .indicator
                .set_state(Tone::Good, texts.status_healthy);
            narrow_shell.primary.set_label(texts.dashboard.disable);
            narrow_shell.set_status(texts.routing_active, texts.routing_active);
            drain();
            assert!(narrow_shell.indicator.area.is_mapped());
            let settings = narrow_shell.indicator.area.settings();
            let animations = settings.is_gtk_enable_animations();
            assert_eq!(narrow_shell.indicator.is_pulsing(), animations);
            settings.set_gtk_enable_animations(false);
            assert!(!narrow_shell.indicator.is_pulsing());
            settings.set_gtk_enable_animations(true);
            assert!(narrow_shell.indicator.is_pulsing());
            narrow_shell.indicator.area.hide();
            assert!(!narrow_shell.indicator.is_pulsing());
            narrow_shell.indicator.area.show();
            assert!(narrow_shell.indicator.is_pulsing());
            settings.set_gtk_enable_animations(animations);
            screenshot(&narrow, &format!("header-active-{tag}.png"));
            narrow_shell
                .indicator
                .set_state(Tone::Inactive, texts.routing_inactive);
            narrow_shell.primary.set_label(texts.dashboard.enable);
            narrow_shell.set_status(texts.routing_inactive, texts.routing_inactive);
            drain();
            assert!(!narrow_shell.indicator.is_pulsing());
            screenshot(&narrow, &format!("header-inactive-{tag}.png"));
        }
        let shown = find_named(narrow_shell.root.upcast_ref(), "navigation")
            .unwrap()
            .downcast::<adw::Squeezer>()
            .unwrap()
            .visible_child()
            .expect("one tab layout is shown");
        // Names stay at the normal text size; larger text may leave only icons.
        let names = shown.widget_name() == "navigation-compact";
        let dpi = gtk::Settings::default().unwrap().gtk_xft_dpi() / 1024;
        assert!(
            names || (dpi > 96 && shown.widget_name() == "navigation-icons"),
            "{} at {dpi} DPI",
            shown.widget_name()
        );
        for section in ["overview", "rules", "applications", "connections", "events"] {
            let button = find_mapped(&shown, section)
                .unwrap_or_else(|| panic!("navigation button {section} is shown"));
            assert!(
                fully_inside(&button, &narrow),
                "navigation button {section} fits a 420 px window without scrolling"
            );
            if !names {
                continue;
            }
            let label = button
                .downcast::<gtk::ToggleButton>()
                .unwrap()
                .child()
                .unwrap()
                .last_child()
                .unwrap()
                .downcast::<gtk::Label>()
                .expect("narrow tabs keep their names");
            assert!(label.is_mapped() && !label.text().is_empty());
        }
        narrow_shell.primary.grab_focus();
        screenshot(&narrow, &format!("overview-narrow-{tag}.png"));
        narrow.destroy();
        ui.shell.select(Section::Connections);
        assert_eq!(stack.visible_child_name().as_deref(), Some("connections"));
        for (tab, active) in [("overview", false), ("connections", true)] {
            assert_eq!(
                find_named(window.upcast_ref(), tab)
                    .unwrap()
                    .downcast::<gtk::ToggleButton>()
                    .unwrap()
                    .is_active(),
                active,
                "navigation button {tab} follows the selected section"
            );
        }
        assert!(find_named(window.upcast_ref(), "quota-bar-vinn").is_some());
        assert!(
            stack
                .child_by_name("connections")
                .unwrap()
                .measure(gtk::Orientation::Horizontal, -1)
                .0
                <= 360,
            "Connections fits a 360 px window"
        );
        let totals = find_named(window.upcast_ref(), "lane-usage-ethernet")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert_eq!(
            totals.text(),
            if tr {
                "Son 7 gün ↓ 15,2 GB ↑ 2,1 GB"
            } else {
                "Last 7 days ↓ 15.2 GB ↑ 2.1 GB"
            }
        );
        wait_for(|| totals.is_mapped());
        screenshot(&window, &format!("connections-usage-{tag}.png"));
        find_named(window.upcast_ref(), "events")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .emit_clicked();
        let read = next_request(&requests);
        assert_eq!(
            read.request,
            DaemonRequest::ListEvents {
                category: EventCategory::All
            }
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    read.request_id,
                    DaemonResult::Events(history.clone()),
                ),
            })
            .unwrap();
        let page = find_named(window.upcast_ref(), "events-page").unwrap();
        wait_for(|| page.is_mapped() && row_count(&page, "events-list") == 5);
        let expected = if tr {
            [
                "Yönlendirme uygulanamadı, önceki ayar geri yüklendi",
                "VINN kotasının %80'i kullanıldı — 16,0 / 20 GB",
                "Ethernet kesildi, VINN'e geçildi — IPv4 ve IPv6",
                "Ethernet'e geri dönüldü — 7 dk yedekte, 410 MB",
                "“chatgpt.com” kuralı uygulandı",
            ]
        } else {
            [
                "Routing could not be applied, previous settings restored",
                "VINN quota is 80% used — 16.0 / 20 GB",
                "Ethernet disconnected, switched to VINN — IPv4 and IPv6",
                "Returned to Ethernet — 7 min on backup, 410 MB",
                "Rule “chatgpt.com” applied",
            ]
        };
        for title in expected {
            assert!(has_text(&page, title), "{title}");
        }
        let expand = find_named(&page, "event-detail-0")
            .unwrap()
            .downcast::<gtk::Expander>()
            .unwrap();
        assert!(!expand.is_expanded());
        assert_eq!(expand.label().as_deref(), Some(texts.technical_details));
        let row_body = expand.parent().unwrap();
        let title = row_body
            .first_child()
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        let time = title
            .next_sibling()
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert_eq!(title.xalign(), 0.0);
        assert_eq!(time.xalign(), 0.0);
        assert_eq!(
            time.next_sibling().unwrap(),
            expand.clone().upcast::<gtk::Widget>()
        );
        expand.set_expanded(true);
        let detail = find_named(&page, "event-detail-text-0")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert!(detail.is_ancestor(&expand));
        assert!(detail.is_selectable());
        assert_eq!(
            detail.text(),
            "DAEMON_RECONCILIATION_FAILED · failure · rollback: ok"
        );
        assert!(has_text(&page, texts.usage.events_retention));
        screenshot(&window, &format!("events-tab-{tag}.png"));
        for (filter, category) in [
            ("problems", EventCategory::Problems),
            ("transitions", EventCategory::Transitions),
            ("rules", EventCategory::Rules),
            ("quota", EventCategory::Quota),
            ("all", EventCategory::All),
        ] {
            find_named(&page, &format!("events-filter-{filter}"))
                .unwrap()
                .downcast::<gtk::ToggleButton>()
                .unwrap()
                .set_active(true);
            let read = next_request(&requests);
            assert_eq!(read.request, DaemonRequest::ListEvents { category });
            let filtered: Vec<_> = history
                .iter()
                .filter(|event| category == EventCategory::All || event.kind.category() == category)
                .cloned()
                .collect();
            let count = filtered.len();
            events
                .try_send(DaemonToUi::Response {
                    epoch: 1,
                    response: DaemonResponse::success(
                        read.request_id,
                        DaemonResult::Events(filtered),
                    ),
                })
                .unwrap();
            wait_for(|| row_count(&page, "events-list") == count);
        }
        // A late Quota reply must not replace All or trigger another read.
        events
            .try_send(DaemonToUi::Event {
                epoch: 1,
                event: DaemonEvent::EventRecorded { sequence: 2 },
            })
            .unwrap();
        let all_read = next_request(&requests);
        assert_eq!(
            all_read.request,
            DaemonRequest::ListEvents {
                category: EventCategory::All
            }
        );
        find_named(&page, "events-filter-quota")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .set_active(true);
        let quota_read = next_request(&requests);
        assert_eq!(
            quota_read.request,
            DaemonRequest::ListEvents {
                category: EventCategory::Quota
            }
        );
        find_named(&page, "events-filter-all")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .set_active(true);
        drain();
        assert!(
            requests.try_recv().is_err(),
            "the pending All read is coalesced"
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    all_read.request_id,
                    DaemonResult::Events(history.clone()),
                ),
            })
            .unwrap();
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(
                    quota_read.request_id,
                    DaemonResult::Events(vec![history[1].clone()]),
                ),
            })
            .unwrap();
        drain();
        assert!(requests.try_recv().is_err());
        wait_for(|| row_count(&page, "events-list") == 5);
        let clear = find_named(&page, "events-clear")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        for cancel in 0..3 {
            clear.emit_clicked();
            drain();
            let dialog = transient(&window);
            assert_eq!(
                dialog.title().as_deref(),
                Some(texts.usage.events_clear_confirm)
            );
            assert!(
                requests.try_recv().is_err(),
                "opening confirmation is read-only"
            );
            match cancel {
                0 => escape(&dialog),
                1 => find_button(dialog.upcast_ref(), texts.cancel)
                    .unwrap()
                    .emit_clicked(),
                _ => dialog.close(),
            }
            drain();
            assert!(
                requests.try_recv().is_err(),
                "cancel, Escape and close send nothing"
            );
        }
        clear.emit_clicked();
        drain();
        let dialog = transient(&window);
        let confirm = find_button(dialog.upcast_ref(), texts.usage.events_clear).unwrap();
        confirm.emit_clicked();
        confirm.emit_clicked();
        let read = next_request(&requests);
        assert_eq!(read.request, DaemonRequest::ClearEvents);
        assert!(
            requests.try_recv().is_err(),
            "confirmation sends exactly one ClearEvents"
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(read.request_id, DaemonResult::EventsCleared),
            })
            .unwrap();
        wait_for(|| row_count(&page, "events-list") == 0);
        assert!(history_status.is_visible());
        assert_eq!(history_status.title(), texts.ux.no_events_title);
        let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
        assert!(ui.last_desktop_notice.borrow().is_none());
        let mut hidden_notice = None;
        for (sequence, crossing, expected) in [
            (
                3,
                QuotaCrossing::Warning {
                    used: 16_000_000_000,
                    limit: 20_000_000_000,
                },
                if tr {
                    "VINN kotasının %80'i doldu — 16,0 / 20 GB · 4 GB kaldı · 1 Aralık'ta yenilenir"
                } else {
                    "VINN quota is 80% used — 16.0 / 20 GB · 4 GB left · renews on 1 December"
                },
            ),
            (
                4,
                QuotaCrossing::Full {
                    used: 20_000_000_000,
                    limit: 20_000_000_000,
                },
                if tr {
                    "VINN kotası doldu — operatörünüz ek ücret alabilir."
                } else {
                    "VINN quota is full — your operator may charge extra."
                },
            ),
        ] {
            if sequence == 3 {
                window.hide();
                drain();
                assert!(!window.is_visible());
            } else {
                window.present();
                wait_for(|| window.is_visible() && window.is_active());
            }
            events
                .try_send(DaemonToUi::Event {
                    epoch: 1,
                    event: DaemonEvent::QuotaCrossed {
                        sequence,
                        lane_id: "vinn".into(),
                        crossing,
                    },
                })
                .unwrap();
            if sequence == 3 {
                wait_for(|| ui.last_desktop_notice.borrow().as_deref() == Some(expected));
                hidden_notice = ui.last_desktop_notice.borrow().clone();
                assert!(
                    !has_text(window.upcast_ref(), expected),
                    "hidden quota event sends no toast"
                );
                while requests.try_recv().is_ok() {}
                continue;
            }
            wait_for(|| has_text(window.upcast_ref(), expected));
            assert_eq!(
                *ui.last_desktop_notice.borrow(),
                hidden_notice,
                "visible active window only toasts"
            );
            find_button(window.upcast_ref(), texts.usage.detail)
                .unwrap()
                .emit_clicked();
            drain();
            let detail = transient(&window);
            assert_eq!(detail.widget_name(), "lane-detail");
            assert_eq!(detail.title().as_deref(), Some("VINN"));
            escape(&detail);
            while requests.try_recv().is_ok() {}
        }
        // Leaving the Events tab hides the page; returning re-reads the
        // selected category.
        while requests.try_recv().is_ok() {}
        for (tab, mapped) in [("overview", false), ("events", true)] {
            find_named(window.upcast_ref(), tab)
                .unwrap()
                .downcast::<gtk::ToggleButton>()
                .unwrap()
                .emit_clicked();
            drain();
            assert_eq!(page.is_mapped(), mapped, "{tab}");
        }
        assert_eq!(
            next_request(&requests).request,
            DaemonRequest::ListEvents {
                category: ui.events_page.category()
            }
        );
        assert_eq!(
            std::fs::read(path).unwrap(),
            before,
            "event history never edits routing configuration"
        );
        window.destroy();
        drain();
    }

    fn assert_usage_screens(app: &adw::Application, language: routelane::config::Language) {
        use routelane::{
            domain::{Lane, LaneFailurePolicy},
            ipc::DaemonResponse,
            usage::{
                quota::LaneQuota,
                service::{LaneUsage, QuotaStatus, UsageRate, UsageReport},
                LocalDate, UsageTotals,
            },
        };
        fn has_label(widget: &gtk::Widget, text: &str) -> bool {
            if widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|label| label.text() == text)
            {
                return true;
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                if has_label(&current, text) {
                    return true;
                }
                child = current.next_sibling();
            }
            false
        }
        let texts = language.texts();
        let tr = language == routelane::config::Language::Tr;
        let tag = if tr { "tr" } else { "en" };
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("config.json");
        let mut profile = empty_default_profile();
        profile.lanes = [
            ("ethernet", "Ethernet", "eth0"),
            ("vinn", "VINN", "usb0"),
            ("wifi", "Wi-Fi", "wlp2s0"),
            ("offline", "Offline quota", "usb9"),
        ]
        .into_iter()
        .map(|(id, name, interface)| Lane {
            id: id.into(),
            name: name.into(),
            interface: interface.into(),
            fallback_lane: None,
            failure_policy: LaneFailurePolicy::Block,
        })
        .collect();
        let document = ConfigV4 {
            language,
            profiles: vec![profile],
            ..ConfigV4::default()
        };
        ConfigRepository::new(&path).save(&document).unwrap();
        let before = std::fs::read(&path).unwrap();
        let (sender, requests) = async_channel::unbounded();
        let (events, receiver) = async_channel::unbounded();
        let window =
            build_window_with_repository(app, sender, receiver, ConfigRepository::new(&path));
        events
            .try_send(DaemonToUi::ConnectionEstablished { epoch: 1 })
            .unwrap();
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: DaemonStatus {
                    generation: 0,
                    event_sequence: 0,
                    health: HealthReport::inactive(),
                    desired_profile_id: None,
                    applied_profile_id: None,
                    last_error: None,
                    primary: Default::default(),
                },
                profiles: vec![],
            })
            .unwrap();
        drain();
        answer_initial_overview_reads(&requests, &events);
        // Exercise the same read-only controller action used by the usage poll.
        gtk::prelude::WidgetExt::activate_action(&window, "win.refresh-usage", None).unwrap();
        let read = next_request(&requests);
        assert_eq!(read.request, DaemonRequest::GetUsage { fast_lane: None });
        let date = |value| LocalDate::parse(value).unwrap();
        let mut report = UsageReport {
            lanes: vec![
                LaneUsage {
                    lane_id: "ethernet".into(),
                    interface: "eth0".into(),
                    available: true,
                    today: UsageTotals {
                        rx: 3_100_000_000,
                        tx: 420_000_000,
                    },
                    quota: None,
                    daily: vec![(
                        date("2026-11-09"),
                        UsageTotals {
                            rx: 3_100_000_000,
                            tx: 420_000_000,
                        },
                    )],
                    rate: None,
                    recent_rates: vec![],
                },
                LaneUsage {
                    lane_id: "vinn".into(),
                    interface: "usb0".into(),
                    available: true,
                    today: UsageTotals {
                        rx: 1_000_000_000,
                        tx: 100_000_000,
                    },
                    quota: Some(QuotaStatus {
                        settings: LaneQuota {
                            enabled: true,
                            limit_bytes: 20_000_000_000,
                            reset_day: 1,
                            warn_percent: 80,
                            stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                            use_anyway: None,
                        },
                        period_start: date("2026-11-01"),
                        next_reset: date("2026-12-01"),
                        used_bytes: 12_400_000_000,
                        measured: UsageTotals {
                            rx: 11_100_000_000,
                            tx: 1_300_000_000,
                        },
                    }),
                    daily: (1..=9)
                        .map(|day| {
                            (
                                LocalDate {
                                    year: 2026,
                                    month: 11,
                                    day,
                                },
                                UsageTotals {
                                    rx: [21, 9, 4, 0, 13, 3, 7, 28, 16][day as usize - 1]
                                        * 100_000_000,
                                    tx: 100_000_000 * u64::from(day != 4),
                                },
                            )
                        })
                        .collect(),
                    rate: Some(UsageRate {
                        rx_per_second: 1_800_000,
                        tx_per_second: 120_000,
                    }),
                    recent_rates: (0..60u64)
                        .map(|second| UsageRate {
                            rx_per_second: 900_000 + (second * second * 7919) % 900_001,
                            tx_per_second: 60_000 + (second * 7919) % 300_001,
                        })
                        .collect(),
                },
                LaneUsage {
                    lane_id: "wifi".into(),
                    interface: "wlp2s0".into(),
                    available: false,
                    today: UsageTotals::default(),
                    quota: None,
                    daily: vec![],
                    rate: None,
                    recent_rates: vec![],
                },
            ],
        };
        let mut offline = report.lanes[1].clone();
        offline.lane_id = "offline".into();
        offline.interface = "usb9".into();
        offline.available = false;
        offline.rate = None;
        offline.recent_rates.clear();
        report.lanes.push(offline);
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: routelane::ipc::DaemonResponse::success(
                    read.request_id,
                    DaemonResult::Usage(report),
                ),
            })
            .unwrap();
        find_named(window.upcast_ref(), "connections")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .emit_clicked();
        drain();
        let row = |id| {
            find_named(window.upcast_ref(), &format!("lane-row-{id}"))
                .unwrap()
                .downcast::<adw::ActionRow>()
                .unwrap()
        };
        let ethernet = row("ethernet");
        let vinn = row("vinn");
        let wifi = row("wifi");
        let offline = row("offline");
        assert_eq!(
            offline.subtitle().as_deref(),
            Some(if tr {
                "usb9 · Bu dönem 12,4 / 20 GB · Bağlı değil"
            } else {
                "usb9 · This period 12.4 / 20 GB · Not connected"
            })
        );
        assert!(has_label(
            offline.upcast_ref(),
            if tr { "Kota %62" } else { "Quota 62%" }
        ));
        let bar = find_named(offline.upcast_ref(), "quota-bar-offline").unwrap();
        assert!(bar.is_visible());
        assert!(bar.is::<gtk::DrawingArea>());
        assert_eq!(
            ethernet.subtitle().as_deref(),
            Some(if tr {
                "eth0 · Bugün ↓ 3,1 GB ↑ 420 MB"
            } else {
                "eth0 · Today ↓ 3.1 GB ↑ 420 MB"
            })
        );
        assert_eq!(
            vinn.subtitle().as_deref(),
            Some(if tr {
                "usb0 · Bu dönem 12,4 / 20 GB"
            } else {
                "usb0 · This period 12.4 / 20 GB"
            })
        );
        assert_eq!(
            wifi.subtitle().as_deref(),
            Some(if tr {
                "wlp2s0 · Bağlı değil"
            } else {
                "wlp2s0 · Not connected"
            })
        );
        assert!(has_label(
            vinn.upcast_ref(),
            if tr { "Kota %62" } else { "Quota 62%" }
        ));
        assert!(!has_label(
            ethernet.upcast_ref(),
            if tr { "Kota %62" } else { "Quota 62%" }
        ));
        // Like Rules, a connection row keeps Edit and Delete in one menu.
        let lane_menu = find_named(vinn.upcast_ref(), "lane-menu")
            .expect("the connection row has a menu")
            .downcast::<gtk::MenuButton>()
            .unwrap();
        for label in [texts.ux.edit, texts.delete_lane] {
            let item = crate::ui::form::menu_action(&lane_menu, label)
                .unwrap_or_else(|| panic!("{label} is in the row menu"));
            assert!(item.ancestor(gtk::Popover::static_type()).is_some());
        }
        assert!(
            find_button(vinn.upcast_ref(), texts.ux.edit)
                .is_none_or(|edit| edit.ancestor(gtk::Popover::static_type()).is_some()),
            "no separate Edit button on the row"
        );
        assert!(vinn.is_activatable());
        screenshot(&window, &format!("connections-usage-detail-{tag}.png"));
        vinn.emit_by_name::<()>("activated", &[]);
        let fast = next_request(&requests);
        assert_eq!(
            fast.request,
            DaemonRequest::GetUsage {
                fast_lane: Some("vinn".into())
            }
        );
        // Keep this poll outstanding so screenshot delays cannot introduce extra reads.
        let detail = transient(&window);
        assert_eq!(detail.widget_name(), "lane-detail");
        let header = find_named(detail.upcast_ref(), "lane-detail-header")
            .unwrap()
            .downcast::<adw::HeaderBar>()
            .unwrap();
        let title = header
            .title_widget()
            .unwrap()
            .downcast::<adw::WindowTitle>()
            .unwrap();
        assert_eq!(title.title(), "VINN");
        assert!(header.shows_end_title_buttons());
        assert!(find_button(header.upcast_ref(), texts.ux.edit).is_some());
        assert!(find_button(detail.upcast_ref(), &format!("‹ {}", texts.ux.connections)).is_none());
        let legend = find_named(detail.upcast_ref(), "lane-chart-legend").unwrap();
        assert!(legend.is_visible());
        assert!(has_label(
            detail.upcast_ref(),
            if tr {
                "12,4 GB / 20 GB kullanıldı · yaklaşık"
            } else {
                "12.4 GB / 20 GB used · approximate"
            }
        ));
        assert!(has_label(
            detail.upcast_ref(),
            if tr {
                "Kalan 7,6 GB · 1 Aralık'ta sıfırlanır · %80 uyarı"
            } else {
                "7.6 GB left · resets on 1 December · 80% warning"
            }
        ));
        assert!(has_label(
            detail.upcast_ref(),
            if tr {
                "↓ İndirme (bu dönem)\n11,1 GB · yaklaşık"
            } else {
                "↓ Download (this period)\n11.1 GB · approximate"
            }
        ));
        assert!(has_label(
            detail.upcast_ref(),
            if tr {
                "↑ Yükleme (bu dönem)\n1,3 GB · yaklaşık"
            } else {
                "↑ Upload (this period)\n1.3 GB · approximate"
            }
        ));
        for label in [
            texts.usage.period,
            texts.usage.last_seven_days,
            texts.usage.live_rate,
        ] {
            find_button(detail.upcast_ref(), label)
                .unwrap()
                .emit_clicked();
            drain();
            // One series needs no key; two rates or a daily share do.
            assert_eq!(legend.is_visible(), label != texts.usage.last_seven_days);
            if label == texts.usage.live_rate {
                assert!(has_label(
                    legend.upcast_ref(),
                    &format!(
                        "{}  {}",
                        texts.usage.download,
                        if tr { "1,8 MB/s" } else { "1.8 MB/s" }
                    )
                ));
                screenshot(&detail, &format!("lane-live-{tag}.png"));
            }
        }
        find_button(detail.upcast_ref(), texts.usage.period)
            .unwrap()
            .emit_clicked();
        drain();
        screenshot(&detail, &format!("lane-detail-{tag}.png"));
        let open_quota = || {
            find_named(detail.upcast_ref(), "quota-open")
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .emit_clicked();
            drain();
            transient(&detail)
        };
        let dialog = open_quota();
        assert_eq!(dialog.title().as_deref(), Some(texts.usage.quota_open));
        let spin = |dialog: &gtk::Window, name| {
            find_named(dialog.upcast_ref(), name)
                .unwrap()
                .downcast::<gtk::SpinButton>()
                .unwrap()
        };
        assert!(find_named(dialog.upcast_ref(), "quota-enabled")
            .unwrap()
            .downcast::<gtk::Switch>()
            .unwrap()
            .is_active());
        assert_eq!(spin(&dialog, "quota-limit").value(), 20.0);
        assert_eq!(
            spin(&dialog, "quota-limit").text(),
            if tr { "20,0" } else { "20.0" }
        );
        for input in ["20,5", "20.5"] {
            spin(&dialog, "quota-limit").set_text(input);
            spin(&dialog, "quota-limit").update();
            assert_eq!(spin(&dialog, "quota-limit").value(), 20.5);
            assert_eq!(
                spin(&dialog, "quota-limit").text(),
                if tr { "20,5" } else { "20.5" }
            );
        }
        spin(&dialog, "quota-limit").set_value(20.0);
        assert_eq!(spin(&dialog, "quota-reset-day").value(), 1.0);
        assert_eq!(spin(&dialog, "quota-warn").value(), 80.0);
        assert!((spin(&dialog, "quota-used").value() - 12.4).abs() < 0.001);
        assert!(has_label(dialog.upcast_ref(), texts.usage.quota_note));
        screenshot(&dialog, &format!("quota-dialog-{tag}.png"));
        escape(&dialog);
        assert!(requests.try_recv().is_err(), "Escape sends no request");
        let dialog = open_quota();
        find_button(dialog.upcast_ref(), texts.cancel)
            .unwrap()
            .emit_clicked();
        drain();
        assert!(requests.try_recv().is_err(), "Cancel sends no request");
        let dialog = open_quota();
        dialog.close();
        drain();
        assert!(requests.try_recv().is_err(), "Close sends no request");
        let dialog = open_quota();
        // Invalid manual text keeps the dialog open and sends nothing.
        spin(&dialog, "quota-limit").set_text("invalid");
        let invalid_save = find_named(dialog.upcast_ref(), "quota-save")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        invalid_save.emit_clicked();
        drain();
        assert!(dialog.is_visible());
        assert!(requests.try_recv().is_err(), "invalid quota sends nothing");
        spin(&dialog, "quota-limit").set_value(25.0);
        let save = find_named(dialog.upcast_ref(), "quota-save")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        save.emit_clicked();
        save.emit_clicked();
        let saved = next_request(&requests);
        assert_eq!(
            saved.request,
            DaemonRequest::SetQuota {
                lane_id: "vinn".into(),
                quota: Some(LaneQuota {
                    enabled: true,
                    limit_bytes: 25_000_000_000,
                    reset_day: 1,
                    warn_percent: 80,
                    stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                    use_anyway: None,
                })
            }
        );
        assert!(
            requests.try_recv().is_err(),
            "double Save sends exactly one SetQuota, unchanged usage sends no correction"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "quota never changes the routing configuration"
        );
        assert!(dialog.is_visible(), "quota dialog waits for daemon reply");
        assert!(!save.is_sensitive(), "Save stays disabled while waiting");
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::failure(
                    saved.request_id,
                    routelane::ipc::IpcError::new(
                        "DAEMON_PROFILE_INVALID",
                        "quota rejected by daemon",
                    ),
                ),
            })
            .unwrap();
        let feedback = find_named(dialog.upcast_ref(), "form-feedback")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        wait_for(|| feedback.is_visible() && save.is_sensitive());
        assert!(dialog.is_visible(), "daemon error keeps quota dialog open");
        assert_eq!(feedback.text(), "quota rejected by daemon");
        save.emit_clicked();
        save.emit_clicked();
        let retry = next_request(&requests);
        assert!(matches!(retry.request, DaemonRequest::SetQuota { .. }));
        assert!(
            requests.try_recv().is_err(),
            "retry still sends one SetQuota"
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(retry.request_id, DaemonResult::QuotaSaved),
            })
            .unwrap();
        wait_for(|| !dialog.is_visible());
        while requests.try_recv().is_ok() {}
        // An enabled quota with edited usage sends one correction after SetQuota.
        let dialog = open_quota();
        spin(&dialog, "quota-used").set_value(16.0);
        let save = find_named(dialog.upcast_ref(), "quota-save")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        save.emit_clicked();
        save.emit_clicked();
        let saved = next_request(&requests);
        assert!(
            matches!(saved.request, DaemonRequest::SetQuota { lane_id, quota: Some(_) } if lane_id.as_str() == "vinn")
        );
        assert!(dialog.is_visible());
        assert!(!save.is_sensitive());
        assert!(
            requests.try_recv().is_err(),
            "correction waits for quota success"
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(saved.request_id, DaemonResult::QuotaSaved),
            })
            .unwrap();
        let correction = next_request(&requests);
        assert_eq!(
            correction.request,
            DaemonRequest::CorrectUsage {
                lane_id: "vinn".into(),
                used_bytes: 16_000_000_000
            }
        );
        assert!(
            dialog.is_visible(),
            "dialog also waits for correction reply"
        );
        assert!(
            requests.try_recv().is_err(),
            "double Save sends one correction"
        );
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(correction.request_id, DaemonResult::QuotaSaved),
            })
            .unwrap();
        wait_for(|| !dialog.is_visible());
        while requests.try_recv().is_ok() {}
        let dialog = open_quota();
        spin(&dialog, "quota-used").set_value(17.0);
        find_named(dialog.upcast_ref(), "quota-enabled")
            .unwrap()
            .downcast::<gtk::Switch>()
            .unwrap()
            .set_active(false);
        let save = find_named(dialog.upcast_ref(), "quota-save")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        save.emit_clicked();
        save.emit_clicked();
        let saved = next_request(&requests);
        assert_eq!(
            saved.request,
            DaemonRequest::SetQuota {
                lane_id: "vinn".into(),
                quota: None
            }
        );
        assert!(
            requests.try_recv().is_err(),
            "disabled quota sends no correction"
        );
        assert!(dialog.is_visible());
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(saved.request_id, DaemonResult::QuotaSaved),
            })
            .unwrap();
        wait_for(|| !dialog.is_visible());
        while requests.try_recv().is_ok() {}
        // Allowing the stop saves the quota first, then the profile.
        let dialog = open_quota();
        let switch = |name| {
            find_named(dialog.upcast_ref(), name)
                .unwrap()
                .downcast::<gtk::Switch>()
                .unwrap()
        };
        assert!(!switch("quota-stop").is_active());
        assert!(!spin(&dialog, "quota-stop-percent").is_sensitive());
        assert!(find_named(dialog.upcast_ref(), "quota-anyway").is_none());
        switch("quota-stop").set_active(true);
        drain();
        spin(&dialog, "quota-stop-percent").set_value(90.0);
        screenshot(&dialog, &format!("quota-stop-{tag}.png"));
        find_named(dialog.upcast_ref(), "quota-save")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        let saved = next_request(&requests);
        assert!(matches!(
            &saved.request,
            DaemonRequest::SetQuota { quota: Some(quota), .. } if quota.stop_percent == 90
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: DaemonResponse::success(saved.request_id, DaemonResult::QuotaSaved),
            })
            .unwrap();
        wait_for(|| !dialog.is_visible());
        wait_for(|| {
            String::from_utf8(std::fs::read(&path).unwrap())
                .unwrap()
                .split_whitespace()
                .collect::<String>()
                .contains("\"quota_stop\":[\"vinn\"]")
        });
        detail.destroy();
        drain();
        while requests.try_recv().is_ok() {}
        // A stopped connection is named on Overview and can be opened there.
        let applied = LAST_UI.with(|slot| {
            let ui = slot.borrow().upgrade().unwrap();
            let id = ui.profile.borrow().id.clone();
            ui.shell.select(Section::Overview);
            id
        });
        let mut primary = routelane::backend::RuntimeStatus::default();
        primary.stopped.insert("vinn".into());
        events
            .try_send(DaemonToUi::Snapshot {
                epoch: 1,
                status: DaemonStatus {
                    generation: 1,
                    event_sequence: 1,
                    health: HealthReport::inactive(),
                    desired_profile_id: Some(applied.clone()),
                    applied_profile_id: Some(applied),
                    last_error: None,
                    primary,
                },
                profiles: vec![],
            })
            .unwrap();
        wait_for(|| find_named(window.upcast_ref(), "overview-use-anyway").is_some());
        drain();
        screenshot(&window, &format!("overview-stopped-{tag}.png"));
        find_named(window.upcast_ref(), "overview-use-anyway")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        drain();
        let sent = std::iter::from_fn(|| requests.try_recv().ok())
            .filter_map(|message| match message {
                UiToDaemon::Request(request) => Some(request.request),
                _ => None,
            })
            .filter_map(|request| match request {
                DaemonRequest::SetQuota { lane_id, quota } => Some((lane_id, quota?)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0.as_str(), "vinn");
        assert!(sent[0].1.use_anyway.is_some());
        window.destroy();
        drain();
    }

    /// Scope selection and the preview gate on a profile with a lab rule.
    fn assert_routing_scope_and_activation_preview(
        app: &adw::Application,
        language: routelane::config::Language,
    ) {
        use routelane::backend::RoutingWarning;
        use routelane::domain::{
            InterfaceSelector, Lane, LaneFailurePolicy, RuleTarget, UnmatchedTraffic,
        };
        let texts = language.texts();
        let tag = format!("{language:?}").to_lowercase();
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("config.json");
        let mut document = ConfigV4 {
            language,
            ..ConfigV4::default()
        };
        let mut profile = empty_default_profile();
        profile.lanes = [("ethernet", "eth0"), ("vinn", "usb0")]
            .into_iter()
            .map(|(id, interface)| Lane {
                id: id.into(),
                name: id.to_owned(),
                interface: InterfaceSelector::from(interface),
                fallback_lane: None,
                failure_policy: LaneFailurePolicy::Block,
            })
            .collect();
        profile.rules.push(Rule {
            id: "lab-route".into(),
            enabled: true,
            priority: 10,
            source: RuleSource::Any,
            target: RuleTarget::Cidr("10.65.201.0/24".parse().unwrap()),
            action: RuleAction::Route("ethernet".into()),
        });
        document.profiles.push(profile);
        ConfigRepository::new(&path).save(&document).unwrap();
        let stored = || std::fs::read(&path).unwrap();
        let before = stored();

        let (sender, requests) = async_channel::unbounded();
        let (events, receiver) = async_channel::unbounded();
        let window =
            build_window_with_repository(app, sender, receiver, ConfigRepository::new(&path));
        let snapshot = |epoch| {
            events
                .try_send(DaemonToUi::ConnectionEstablished { epoch })
                .unwrap();
            events
                .try_send(DaemonToUi::Snapshot {
                    epoch,
                    status: DaemonStatus {
                        generation: 0,
                        event_sequence: 0,
                        health: HealthReport::inactive(),
                        desired_profile_id: None,
                        applied_profile_id: None,
                        last_error: None,
                        primary: Default::default(),
                    },
                    profiles: vec![],
                })
                .unwrap();
            drain();
        };
        snapshot(1);
        answer_initial_overview_reads(&requests, &events);
        find_named(window.upcast_ref(), "connections")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .emit_clicked();
        drain();
        let scope = find_named(window.upcast_ref(), "routing-scope")
            .unwrap()
            .downcast::<adw::ComboRow>()
            .unwrap();
        assert_eq!(scope.selected(), 0, "selective is the default scope");
        assert!(
            scope.is_focusable() || scope.can_focus(),
            "keyboard reachable"
        );
        screenshot(&window, &format!("connections-scope-{tag}.png"));

        // Escape on the scope confirmation changes nothing.
        scope.set_selected(1);
        drain();
        let dialog = transient(&window);
        assert_eq!(
            dialog.title().as_deref(),
            Some(texts.primary.scope_change_heading)
        );
        assert_confirmation_style(
            &dialog,
            texts,
            texts.confirm,
            texts.primary.scope_change_heading,
            false,
        );
        screenshot(&dialog, &format!("scope-confirmation-{tag}.png"));
        escape(&dialog);
        drain();
        assert_eq!(scope.selected(), 0, "Escape restores the saved scope");
        assert_eq!(stored(), before);
        assert!(requests.try_recv().is_err());

        let activate = || {
            find_named(window.upcast_ref(), "routing-primary")
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .emit_clicked();
            let request = next_request(&requests);
            assert!(matches!(request.request, DaemonRequest::PreviewProfile(_)));
            request
        };

        // The lab rule is disclosed before any save; Cancel sends nothing.
        let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
        ui.route_from_tray(crate::ui::tray::TrayRoutingAction::Enable);
        ui.route_from_tray(crate::ui::tray::TrayRoutingAction::Enable);
        let preview = next_request(&requests);
        assert!(matches!(preview.request, DaemonRequest::PreviewProfile(_)));
        assert!(
            requests.try_recv().is_err(),
            "double tray activation previews only once"
        );
        reply_preview(
            &events,
            1,
            &preview,
            vec![RoutingWarning::LocalNetworkRule {
                rule_id: "lab-route".into(),
                network: "10.65.201.0/24".parse().unwrap(),
            }],
        );
        let dialog = transient(&window);
        assert_eq!(
            dialog.title().as_deref(),
            Some(texts.primary.impact_heading)
        );
        assert_confirmation_style(
            &dialog,
            texts,
            texts.enable_routing,
            texts.primary.impact_heading,
            false,
        );
        screenshot(&dialog, &format!("impact-confirmation-{tag}.png"));
        ui.route_from_tray(crate::ui::tray::TrayRoutingAction::Enable);
        assert!(
            requests.try_recv().is_err(),
            "an open confirmation cannot be bypassed from the tray"
        );
        escape(&dialog);
        drain();
        assert!(
            requests.try_recv().is_err(),
            "cancelled impact applies nothing"
        );
        assert_eq!(stored(), before, "and saves nothing");

        // A helper that cannot observe the networks: no dialog, no apply.
        let preview = activate();
        events
            .try_send(DaemonToUi::Response {
                epoch: 1,
                response: routelane::ipc::DaemonResponse::failure(
                    preview.request_id.clone(),
                    routelane::ipc::IpcError::new("DAEMON_PREVIEW_UNAVAILABLE", "not observed"),
                ),
            })
            .unwrap();
        drain();
        assert!(visible_dialog(&window).is_none());
        assert!(requests.try_recv().is_err());

        // A reply from before a reconnect approves nothing.
        let preview = activate();
        snapshot(2);
        answer_overview_reads(&requests, &events, 2);
        reply_preview(&events, 1, &preview, vec![]);
        assert!(visible_dialog(&window).is_none());
        assert!(requests.try_recv().is_err());
        assert_eq!(stored(), before);

        // A current preview without warnings activates exactly once.
        let preview = activate();
        reply_preview(&events, 2, &preview, vec![]);
        let apply = next_request(&requests);
        let DaemonRequest::ApplyPreviewed {
            profile: applied, ..
        } = &apply.request
        else {
            panic!("ApplyProfile expected after a current preview");
        };
        assert_eq!(
            applied.routing.unmatched_traffic,
            UnmatchedTraffic::PreserveSystem
        );
        assert!(requests.try_recv().is_err());

        find_named(window.upcast_ref(), "overview")
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap()
            .emit_clicked();
        drain();
        screenshot(&window, &format!("overview-scope-{tag}.png"));
        window.destroy();
        drain();
    }

    fn assert_saved_edits_survive_reopening(app: &adw::Application) {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("config.json");
        let named = |name: &str| {
            let mut profile = empty_default_profile();
            profile.name = name.into();
            profile
        };
        let snapshot = |sequence, name: &str| DaemonToUi::Snapshot {
            epoch: 1,
            status: DaemonStatus {
                generation: 0,
                event_sequence: sequence,
                health: HealthReport::inactive(),
                desired_profile_id: Some("default".into()),
                applied_profile_id: None,
                last_error: None,
                primary: Default::default(),
            },
            profiles: vec![named(name)],
        };
        let shown = |stored: Option<&str>, daemon: &[&str]| {
            if let Some(name) = stored {
                let document = ConfigV4 {
                    profiles: vec![named(name)],
                    ..Default::default()
                };
                ConfigRepository::new(&path).save(&document).unwrap();
            }
            let (sender, requests) = async_channel::unbounded();
            let (events, receiver) = async_channel::unbounded();
            let window =
                build_window_with_repository(app, sender, receiver, ConfigRepository::new(&path));
            let ui = LAST_UI.with(|slot| slot.borrow().upgrade().unwrap());
            events
                .try_send(DaemonToUi::ConnectionEstablished { epoch: 1 })
                .unwrap();
            for (sequence, name) in daemon.iter().enumerate() {
                events.try_send(snapshot(sequence as u64, name)).unwrap();
                drain();
                if sequence == 0 {
                    answer_initial_overview_reads(&requests, &events);
                }
            }
            let names = (
                ui.profile.borrow().name.clone(),
                ui.document.borrow().profiles[0].name.clone(),
            );
            assert_eq!(names.0, names.1);
            window.destroy();
            drain();
            names.0
        };
        // Without a file the daemon's profile is the only one.
        assert_eq!(shown(None, &["Daemon"]), "Daemon");
        // An edit saved while routing was off is newer than the daemon's copy.
        assert_eq!(shown(Some("Edited"), &["Applied", "Applied"]), "Edited");
        // Another client's change is still adopted when nothing differs here.
        assert_eq!(shown(Some("Applied"), &["Applied", "From CLI"]), "From CLI");
    }

    /// Without the local resolver the DNS switch explains itself and can only
    /// be turned off.
    fn assert_rule_dns_needs_the_local_resolver() {
        use crate::ui::site_options::SiteOptions;
        let texts = routelane::config::Language::Tr.texts();
        let options = SiteOptions::new(texts);
        let switch = find_named(options.root.upcast_ref(), "rule-dns").unwrap();
        let row = switch
            .ancestor(adw::ActionRow::static_type())
            .unwrap()
            .downcast::<adw::ActionRow>()
            .unwrap();
        let mut profile = empty_default_profile();
        for (local_resolver, saved, usable) in [
            (true, false, true),
            (false, false, false),
            (false, true, true),
            (true, true, true),
        ] {
            profile.routing.rule_dns = saved;
            options.update(&profile, true, local_resolver);
            assert_eq!(row.is_sensitive(), usable, "{local_resolver} {saved}");
            let hint = if local_resolver {
                texts.ux.rule_dns_hint
            } else {
                texts.ux.rule_dns_unavailable
            };
            assert_eq!(row.subtitle().as_deref(), Some(hint));
        }
    }

    /// The switches belong to the profile: they are shown only when they can do
    /// something, saved without activating, and restored on reopening.
    fn assert_site_options_are_opt_in(app: &adw::Application) {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("config.json");
        let site = Rule {
            id: "site".into(),
            enabled: true,
            priority: 1,
            source: RuleSource::Any,
            target: routelane::domain::RuleTarget::Domain("site.example".into()),
            action: RuleAction::Block,
        };
        let saved = |name: &str| {
            let routing = &ConfigRepository::new(&path).load().unwrap().profiles[0].routing;
            match name {
                "rule-dns" => routing.rule_dns,
                _ => routing.automatic_addresses,
            }
        };
        for (action, visible) in [(RuleAction::Block, false), (RuleAction::Direct, true)] {
            let mut document = ConfigV4::default();
            let mut profile = empty_default_profile();
            profile.rules = vec![Rule {
                action,
                ..site.clone()
            }];
            document.profiles.push(profile);
            ConfigRepository::new(&path).save(&document).unwrap();
            let (sender, requests) = async_channel::unbounded();
            let (events, receiver) = async_channel::unbounded();
            let window =
                build_window_with_repository(app, sender, receiver, ConfigRepository::new(&path));
            events
                .try_send(DaemonToUi::ConnectionEstablished { epoch: 1 })
                .unwrap();
            events
                .try_send(DaemonToUi::Snapshot {
                    epoch: 1,
                    status: DaemonStatus {
                        generation: 0,
                        event_sequence: 0,
                        health: HealthReport::inactive(),
                        desired_profile_id: None,
                        applied_profile_id: None,
                        last_error: None,
                        primary: Default::default(),
                    },
                    profiles: vec![],
                })
                .unwrap();
            drain();
            answer_initial_overview_reads(&requests, &events);
            LAST_UI.with(|slot| {
                slot.borrow()
                    .upgrade()
                    .unwrap()
                    .shell
                    .select(Section::Rules)
            });
            drain();
            for name in ["automatic-addresses", "rule-dns"] {
                let switch = find_named(window.upcast_ref(), name)
                    .unwrap()
                    .downcast::<gtk::Switch>()
                    .unwrap();
                assert_eq!(switch.is_mapped(), visible, "{name}");
                assert!(!switch.is_active(), "{name} is off by default");
                if visible {
                    switch.set_active(true);
                    drain();
                    wait_for(|| saved(name));
                    // The file is there before the answer; until then the next
                    // change is refused.
                    wait_for(|| {
                        LAST_UI.with(|slot| {
                            let ui = slot.borrow().upgrade().unwrap();
                            let busy = ui.controller.session().is_busy();
                            !busy
                        })
                    });
                    wait_for(|| switch.is_active());
                }
            }
            if visible {
                screenshot(&window, "rules-site-options.png");
            }
            assert!(requests.try_recv().is_err(), "saving activates nothing");
            window.destroy();
            drain();
        }
    }

    fn assert_primary_selection_is_confirmed_cancel_safe_and_reopens(
        app: &adw::Application,
        texts: Texts,
    ) {
        use routelane::domain::{InterfaceSelector, Lane, LaneFailurePolicy, PrimarySelection};
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("config.json");
        let mut document = ConfigV4::default();
        let mut profile = empty_default_profile();
        profile.lanes = [("ethernet", "eth0"), ("vinn", "usb0")]
            .into_iter()
            .map(|(id, interface)| Lane {
                id: id.into(),
                name: id.to_owned(),
                interface: InterfaceSelector::from(interface),
                fallback_lane: None,
                failure_policy: LaneFailurePolicy::Block,
            })
            .collect();
        document.profiles.push(profile);
        ConfigRepository::new(&path).save(&document).unwrap();
        let saved_primary = || {
            ConfigRepository::new(&path).load().unwrap().profiles[0]
                .routing
                .clone()
        };
        let open = || {
            let (sender, requests) = async_channel::unbounded();
            let (events, receiver) = async_channel::unbounded();
            let window =
                build_window_with_repository(app, sender, receiver, ConfigRepository::new(&path));
            events
                .try_send(DaemonToUi::ConnectionEstablished { epoch: 1 })
                .unwrap();
            events
                .try_send(DaemonToUi::Snapshot {
                    epoch: 1,
                    status: DaemonStatus {
                        generation: 0,
                        event_sequence: 0,
                        health: HealthReport::inactive(),
                        desired_profile_id: None,
                        applied_profile_id: None,
                        last_error: None,
                        primary: Default::default(),
                    },
                    profiles: vec![],
                })
                .unwrap();
            drain();
            answer_initial_overview_reads(&requests, &events);
            find_named(window.upcast_ref(), "connections")
                .unwrap()
                .downcast::<gtk::ToggleButton>()
                .unwrap()
                .emit_clicked();
            drain();
            let selector = find_named(window.upcast_ref(), "primary-selector")
                .unwrap()
                .downcast::<adw::ComboRow>()
                .unwrap();
            (window, selector, requests, events)
        };

        let (window, selector, requests, _events) = open();
        assert_eq!(
            selector.selected(),
            0,
            "the OS default is the initial preference"
        );
        selector.set_selected(1);
        drain();
        let dialog = transient(&window);
        assert_eq!(
            dialog.title().as_deref(),
            Some(texts.primary.change_heading)
        );
        assert_eq!(
            dialog
                .default_widget()
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .label()
                .as_deref(),
            Some(texts.cancel),
            "Cancel is the default action"
        );
        escape(&dialog);
        drain();
        assert_eq!(
            selector.selected(),
            0,
            "Escape restores the saved preference"
        );
        assert_eq!(
            saved_primary().primary,
            PrimarySelection::FollowSystemDefault
        );
        assert!(requests.try_recv().is_err());

        selector.set_selected(1);
        drain();
        let dialog = transient(&window);
        find_button(dialog.upcast_ref(), texts.confirm)
            .unwrap()
            .emit_clicked();
        drain();
        wait_for(|| saved_primary().primary == PrimarySelection::Lane("ethernet".into()));
        assert_eq!(saved_primary().backups, vec!["vinn".into()]);
        // The order is readable without opening the backup list.
        let order = find_named(window.upcast_ref(), "primary-backups")
            .unwrap()
            .downcast::<adw::ExpanderRow>()
            .unwrap();
        wait_for(|| order.subtitle() == "vinn");
        assert!(find_named(order.upcast_ref(), "primary-backup-vinn").is_some());
        let settings = order.settings();
        let animations = settings.is_gtk_enable_animations();
        settings.set_gtk_enable_animations(false);
        order.set_expanded(true);
        drain();
        assert!(
            find_named(order.upcast_ref(), "primary-backup-vinn")
                .unwrap()
                .is_mapped(),
            "the backup choices unfold in place"
        );
        screenshot(&window, "connections-backups.png");
        order.set_expanded(false);
        settings.set_gtk_enable_animations(animations);
        assert!(
            requests.try_recv().is_err(),
            "an inactive profile is saved without activating routing"
        );
        // Backup controls stay live after the primary change re-rendered them.
        // Editing is disabled while a save is in flight; rows rebuild after it.
        let settled = |name: &str| {
            let mut found = None;
            wait_for(|| {
                found =
                    find_named(window.upcast_ref(), name).filter(|widget| widget.is_sensitive());
                found.is_some()
            });
            found.unwrap()
        };
        let backup = settled("primary-backup-vinn")
            .downcast::<gtk::CheckButton>()
            .unwrap();
        assert!(backup.is_active());
        backup.set_active(false);
        drain();
        wait_for(|| saved_primary().backups.is_empty());
        let automatic = settled("primary-automatic")
            .downcast::<gtk::Switch>()
            .unwrap();
        automatic.set_active(false);
        drain();
        wait_for(|| !saved_primary().automatic_failover);
        window.destroy();
        drain();

        let (window, selector, _requests, _events) = open();
        assert_eq!(
            selector.selected(),
            1,
            "the confirmed preference survives reopening"
        );
        window.destroy();
        drain();
    }

    #[test]
    fn partial_daemon_profile_snapshot_merges_without_deleting_local_profiles() {
        let mut document = ConfigV4::default();
        let mut selected = empty_default_profile();
        document.profiles.push(selected.clone());
        let mut other = selected.clone();
        other.id = "other".into();
        document.profiles.push(other);
        let mut replacement = selected.clone();
        replacement.name = "Canonical".into();
        reconcile_profiles(&mut document, &mut selected, vec![replacement], true);
        assert_eq!(selected.name, "Canonical");
        assert_eq!(document.profiles.len(), 2);
    }

    #[test]
    fn snapshot_preserves_local_failed_apply_draft() {
        let mut selected = empty_default_profile();
        selected.name = "Local edit".into();
        let mut document = ConfigV4 {
            profiles: vec![selected.clone()],
            ..Default::default()
        };
        reconcile_profiles(
            &mut document,
            &mut selected,
            vec![empty_default_profile()],
            false,
        );
        assert_eq!(selected.name, "Local edit");
        assert_eq!(document.profiles[0].name, "Local edit");
    }

    #[test]
    fn canonical_profile_survives_a_later_language_save() {
        let mut selected = empty_default_profile();
        let mut document = ConfigV4::default();
        let mut canonical = selected.clone();
        canonical.name = "Canonical".into();
        reconcile_profiles(&mut document, &mut selected, vec![canonical], true);
        document.language = routelane::config::Language::En;
        assert_eq!(document.profiles[0].name, "Canonical");
        assert_eq!(selected.id.as_str(), "default");
    }
}
