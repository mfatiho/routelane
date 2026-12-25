use crate::ui::{i18n::Texts, shell::Section};
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use routelane::domain::RuleId;

#[derive(Clone)]
pub struct ListViewState {
    pub query: String,
    pub scroll: f64,
    pub focused_rule: Option<RuleId>,
    control: Option<String>,
    neighbors: Vec<RuleId>,
}

/// The scrolled window that moves the list: the page's own list scroller when
/// the header is fixed, otherwise the scroller that holds the whole page.
fn list_scroll(root: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    let mut own = None;
    descendants(root, &mut |widget| {
        if own.is_none() && widget.widget_name() == "list-scroll" {
            own = widget.downcast_ref::<gtk::ScrolledWindow>().cloned();
        }
    });
    own.or_else(|| {
        root.ancestor(gtk::ScrolledWindow::static_type())
            .and_then(|w| w.downcast::<gtk::ScrolledWindow>().ok())
    })
}

fn descendants(widget: &gtk::Widget, action: &mut impl FnMut(&gtk::Widget)) {
    action(widget);
    let mut child = widget.first_child();
    while let Some(current) = child {
        descendants(&current, action);
        child = current.next_sibling();
    }
}

impl ListViewState {
    pub fn capture(root: &gtk::Widget) -> Self {
        let mut query = String::new();
        let mut focused_rule = None;
        let mut control = None;
        let mut order = vec![];
        let focus = root
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
            .and_then(|window| gtk::prelude::GtkWindowExt::focus(&window));
        descendants(root, &mut |widget| {
            if let Some(search) = widget.downcast_ref::<gtk::SearchEntry>() {
                query = search.text().to_string();
            }
            if let Some(id) = widget
                .widget_name()
                .strip_prefix("rule-")
                .filter(|_| widget.is::<adw::ActionRow>())
            {
                let id = RuleId::from(id);
                order.push(id.clone());
                if focus
                    .as_ref()
                    .is_some_and(|focus| focus == widget || focus.is_ancestor(widget))
                {
                    focused_rule = Some(id);
                    control = focus.as_ref().map(|focus| focus.widget_name().to_string());
                }
            }
        });
        let neighbors = focused_rule
            .as_ref()
            .and_then(|id| order.iter().position(|other| other == id))
            .map(|index| {
                order[index..]
                    .iter()
                    .chain(order[..index].iter().rev())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let scroll = list_scroll(root)
            .map(|w| w.vadjustment().value())
            .unwrap_or(0.0);
        Self {
            query,
            scroll,
            focused_rule,
            control,
            neighbors,
        }
    }
}

#[derive(Clone)]
pub struct ListPage {
    pub root: gtk::Box,
    /// The page column; more groups can follow the list.
    pub body: gtk::Box,
    pub group: adw::PreferencesGroup,
    pub add: gtk::Button,
    empty_add: gtk::Button,
    toolbar: gtk::Widget,
    pub search: gtk::SearchEntry,
    pub feedback: gtk::Label,
    empty: adw::StatusPage,
    texts: Texts,
    section: Section,
}

impl ListPage {
    pub fn remember_view(&self) -> ListViewState {
        ListViewState::capture(self.root.upcast_ref())
    }

    pub fn restore_view(&self, state: &ListViewState) {
        if self.search.text().as_str() != state.query {
            self.search.set_text(&state.query);
        }
        if state.focused_rule.is_some() {
            let mut target = None;
            for id in &state.neighbors {
                descendants(self.root.upcast_ref(), &mut |widget| {
                    if widget.is::<adw::ActionRow>()
                        && widget.widget_name().as_str() == format!("rule-{}", id.as_str())
                    {
                        descendants(widget, &mut |child| {
                            if target.is_none()
                                && child.widget_name().as_str()
                                    == state.control.as_deref().unwrap_or("rule-enable")
                            {
                                target = Some(child.clone());
                            }
                        });
                    }
                });
                if target.is_some() {
                    break;
                }
            }
            target
                .unwrap_or_else(|| {
                    // The toolbar is hidden once the last item is gone.
                    if self.toolbar.is_visible() {
                        self.add.clone().upcast()
                    } else {
                        self.empty_add.clone().upcast()
                    }
                })
                .grab_focus();
        }
        if let Some(scroll) = list_scroll(self.root.upcast_ref()) {
            let adjustment = scroll.vadjustment();
            let value = state.scroll;
            glib::idle_add_local_once(move || {
                adjustment
                    .set_value(value.min((adjustment.upper() - adjustment.page_size()).max(0.0)))
            });
        }
    }
    /// Rules and Applications keep the add button and search fixed above a
    /// list that scrolls on its own; other pages scroll as a whole.
    pub fn has_fixed_header(section: Section) -> bool {
        matches!(section, Section::Rules | Section::Applications)
    }

    pub fn new(texts: Texts, section: Section) -> Self {
        let fixed = Self::has_fixed_header(section);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let add_label = match section {
            Section::Applications => texts.add_application,
            Section::Connections => texts.ux.add_connection,
            _ => texts.add_rule,
        };
        let add = gtk::Button::with_label(add_label);
        crate::ui::form::wrap_button(&add);
        // Enabling routing is the one highlighted action in the window.
        add.set_valign(gtk::Align::Center);
        // An empty section shows its next step in the middle of the page.
        let empty_add = gtk::Button::with_label(add_label);
        empty_add.set_widget_name(&format!("{}-empty-add", section.name()));
        empty_add.set_halign(gtk::Align::Center);
        empty_add.add_css_class("pill");
        empty_add.add_css_class("suggested-action");
        let forward = add.clone();
        empty_add.connect_clicked(move |_| forward.emit_clicked());
        add.bind_property("sensitive", &empty_add, "sensitive")
            .flags(glib::BindingFlags::SYNC_CREATE)
            .build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text(texts.ux.search)
            .hexpand(true)
            .build();
        search.set_widget_name(&format!("{}-search", section.name()));
        search.set_visible(matches!(section, Section::Rules | Section::Applications));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        if fixed {
            line.append(&search);
        } else {
            let title = gtk::Label::builder()
                .label(texts.ux.connections)
                .xalign(0.0)
                .hexpand(true)
                .build();
            title.add_css_class("heading");
            line.append(&title);
        }
        if section == Section::Rules {
            let check = gtk::Button::builder()
                .icon_name("find-location-symbolic")
                .tooltip_text(texts.site.menu)
                .action_name("win.check-site")
                .valign(gtk::Align::Center)
                .build();
            check.set_widget_name("rules-check-site");
            check.update_property(&[gtk::accessible::Property::Label(texts.site.menu)]);
            line.append(&check);
        }
        line.append(&add);
        let head = gtk::Box::new(gtk::Orientation::Vertical, 6);
        head.set_widget_name(&format!("{}-toolbar", section.name()));
        head.append(&line);
        let hint = match section {
            Section::Rules => Some(texts.ux.rules_hint),
            Section::Applications => Some(texts.ux.applications_hint),
            _ => None,
        };
        if let Some(hint) = hint {
            let hint = gtk::Label::builder()
                .label(hint)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build();
            hint.add_css_class("dim-label");
            hint.add_css_class("caption");
            head.append(&hint);
        }
        let feedback = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .build();
        feedback.add_css_class("error");
        let empty = adw::StatusPage::new();
        empty.set_widget_name(&format!("{}-empty-status", section.name()));
        if !fixed {
            // A page that scrolls as a whole gives the status page only its
            // minimum height; keep it whole and compact.
            empty.add_css_class("compact");
            empty.set_size_request(-1, 240);
        }
        empty.set_child(Some(&empty_add));
        let group = adw::PreferencesGroup::new();
        let body = gtk::Box::new(gtk::Orientation::Vertical, if fixed { 12 } else { 18 });
        body.set_margin_start(12);
        body.set_margin_end(12);
        body.set_margin_bottom(24);
        if fixed {
            let top = gtk::Box::new(gtk::Orientation::Vertical, 12);
            top.set_margin_top(12);
            top.set_margin_start(12);
            top.set_margin_end(12);
            top.append(&head);
            top.append(&feedback);
            root.append(&crate::ui::style::content_clamp(&top));
            // Room for the card shadow, which the scroller would cut off.
            body.set_margin_top(2);
            body.append(&empty);
            body.append(&group);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vscrollbar_policy(gtk::PolicyType::Automatic)
                .vexpand(true)
                .child(&crate::ui::style::content_clamp(&body))
                .build();
            scroll.set_widget_name("list-scroll");
            root.append(&scroll);
        } else {
            body.set_margin_top(12);
            body.append(&head);
            body.append(&feedback);
            body.append(&empty);
            body.append(&group);
            root.append(&crate::ui::style::content_clamp(&body));
        }
        Self {
            root,
            body,
            group,
            add,
            empty_add,
            toolbar: head.upcast(),
            search,
            feedback,
            empty,
            texts,
            section,
        }
    }
    pub fn set_empty(&self, no_items: bool, no_matches: bool) {
        self.empty.set_visible(no_items || no_matches);
        // Nothing to search or list yet: only the next step remains.
        self.toolbar.set_visible(!no_items);
        self.empty_add.set_visible(no_items);
        let (title, icon, description) =
            empty_state(self.texts, self.section, no_items, no_matches);
        self.empty.set_title(title);
        self.empty.set_icon_name(Some(icon));
        self.empty.set_description(Some(description));
    }
}

/// Search feedback only replaces a section's empty state when items exist.
fn empty_state(
    texts: Texts,
    section: Section,
    no_items: bool,
    no_matches: bool,
) -> (&'static str, &'static str, &'static str) {
    if no_matches && !no_items {
        return (
            texts.ux.no_matches_title,
            "system-search-symbolic",
            texts.ux.no_matches,
        );
    }
    match section {
        Section::Applications => (
            texts.ux.no_apps_title,
            "application-x-executable-symbolic",
            texts.ux.no_apps,
        ),
        Section::Connections => (
            texts.ux.no_connections_title,
            "network-wired-symbolic",
            texts.ux.no_connections,
        ),
        Section::Events => (
            texts.ux.no_events_title,
            "document-open-recent-symbolic",
            texts.usage.events_retention,
        ),
        _ => (
            texts.ux.no_rules_title,
            "view-list-symbolic",
            texts.ux.no_rules,
        ),
    }
}

#[cfg(test)]
mod empty_tests {
    use super::*;
    use crate::ui::i18n::LanguageTexts;
    use routelane::config::Language;

    #[test]
    fn empty_states_choose_section_titles_icons_and_search_feedback() {
        for (language, titles, no_matches) in [
            (
                Language::Tr,
                [
                    "Henüz kural yok",
                    "Henüz uygulama yok",
                    "Henüz bağlantı yok",
                ],
                "Eşleşen sonuç yok",
            ),
            (
                Language::En,
                ["No rules yet", "No applications yet", "No connections yet"],
                "No matches",
            ),
        ] {
            let texts = language.texts();
            for ((section, icon, description), title) in [
                (Section::Rules, "view-list-symbolic", texts.ux.no_rules),
                (
                    Section::Applications,
                    "application-x-executable-symbolic",
                    texts.ux.no_apps,
                ),
                (
                    Section::Connections,
                    "network-wired-symbolic",
                    texts.ux.no_connections,
                ),
            ]
            .into_iter()
            .zip(titles)
            {
                assert_eq!(
                    empty_state(texts, section, true, false),
                    (title, icon, description)
                );
                assert_eq!(
                    empty_state(texts, section, true, true),
                    (title, icon, description)
                );
                assert_eq!(
                    empty_state(texts, section, false, true),
                    (no_matches, "system-search-symbolic", texts.ux.no_matches)
                );
            }
        }
    }
}
