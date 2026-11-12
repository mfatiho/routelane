use crate::ui::i18n::Texts;
use gtk4::{self as gtk, prelude::*};
use libadwaita::{self as adw, prelude::*};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Overview,
    Rules,
    Applications,
    Connections,
    Events,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Rules => "rules",
            Self::Applications => "applications",
            Self::Connections => "connections",
            Self::Events => "events",
        }
    }
}

fn navigation_bar(stack: &gtk::Stack, texts: Texts, labels: bool) -> gtk::Box {
    let nav = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    nav.set_widget_name(if labels {
        "navigation-full"
    } else {
        "navigation-compact"
    });
    let mut first: Option<gtk::ToggleButton> = None;
    for (section, label, icon) in [
        (Section::Overview, texts.ux.overview, "view-grid-symbolic"),
        (Section::Rules, texts.ux.rules, "view-list-symbolic"),
        (
            Section::Applications,
            texts.ux.applications,
            "application-x-executable-symbolic",
        ),
        (
            Section::Connections,
            texts.ux.connections,
            "network-wired-symbolic",
        ),
        (
            Section::Events,
            texts.ux.events,
            "document-open-recent-symbolic",
        ),
    ] {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&gtk::Image::from_icon_name(icon));
        if labels {
            content.append(&gtk::Label::new(Some(label)));
        }
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .tooltip_text(label)
            .build();
        // Icon-only tabs keep their name for screen readers.
        button.update_property(&[gtk::accessible::Property::Label(label)]);
        button.set_widget_name(section.name());
        if let Some(first) = &first {
            button.set_group(Some(first));
        } else {
            first = Some(button.clone());
        }
        button.set_active(
            stack
                .visible_child_name()
                .map_or(section == Section::Overview, |name| name == section.name()),
        );
        let pages = stack.clone();
        button.connect_clicked(move |_| pages.set_visible_child_name(section.name()));
        let button_update = button.downgrade();
        stack.connect_visible_child_name_notify(move |stack| {
            if let Some(button) = button_update.upgrade() {
                button.set_active(stack.visible_child_name().as_deref() == Some(section.name()));
            }
        });
        nav.append(&button);
    }
    nav
}

#[derive(Clone)]
pub struct Shell {
    pub root: gtk::Box,
    pub status_row: adw::ActionRow,
    pub primary: gtk::Button,
    pub stack: gtk::Stack,
}

impl Shell {
    pub fn new(texts: Texts) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(12);
        root.set_margin_end(12);
        let status_row = adw::ActionRow::builder().title(texts.ux.checking).build();
        status_row.set_title_lines(2);
        status_row.set_subtitle_lines(0);
        let primary = gtk::Button::with_label(texts.ux.refresh);
        primary.set_widget_name("routing-primary");
        crate::ui::form::wrap_button(&primary);
        if let Some(label) = primary
            .child()
            .and_then(|child| child.downcast::<gtk::Label>().ok())
        {
            // Keep action words intact when ActionRow allocates its suffix.
            label.set_wrap_mode(gtk::pango::WrapMode::Word);
        }
        primary.add_css_class("suggested-action");
        primary.set_valign(gtk::Align::Center);
        let status_layout = gtk::Box::new(gtk::Orientation::Vertical, 6);
        primary.set_halign(gtk::Align::End);
        let status_list = gtk::ListBox::new();
        status_list.set_selection_mode(gtk::SelectionMode::None);
        status_list.add_css_class("boxed-list");
        status_row.set_activatable(false);
        status_row.set_selectable(false);
        status_row.set_focusable(false);
        status_list.append(&status_row);
        status_row.add_suffix(&primary);
        status_layout.append(&status_list);
        root.append(&status_layout);
        let stack = gtk::Stack::builder()
            .vexpand(true)
            .hexpand(true)
            .vhomogeneous(false)
            .hhomogeneous(false)
            .build();
        stack.set_widget_name("sections");
        // The same tabs twice: icon and label, and icon only for narrow
        // windows. The squeezer shows the first one that fits, so the tab bar
        // never needs horizontal scrolling (libadwaita 1.1 has no breakpoints).
        let navigation = adw::Squeezer::builder()
            .homogeneous(false)
            .xalign(0.0)
            .transition_type(adw::SqueezerTransitionType::None)
            .build();
        navigation.set_widget_name("navigation");
        navigation.add(&navigation_bar(&stack, texts, true));
        navigation.add(&navigation_bar(&stack, texts, false));
        root.append(&navigation);
        root.append(&stack);
        Self {
            root,
            status_row,
            primary,
            stack,
        }
    }

    /// A page that scrolls its own content (fixed header above a list).
    pub fn add_fixed_page(&self, section: Section, child: &impl IsA<gtk::Widget>) {
        child.as_ref().set_vexpand(true);
        self.stack.add_named(child, Some(section.name()));
    }

    pub fn add_page(&self, section: Section, child: &impl IsA<gtk::Widget>) {
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .child(child)
            .build();
        self.stack.add_named(&scroll, Some(section.name()));
    }
    pub fn select(&self, section: Section) {
        self.stack.set_visible_child_name(section.name());
    }
    pub fn section(&self) -> Section {
        match self.stack.visible_child_name().as_deref() {
            Some("rules") => Section::Rules,
            Some("applications") => Section::Applications,
            Some("connections") => Section::Connections,
            Some("events") => Section::Events,
            _ => Section::Overview,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ui::i18n::LanguageTexts;
    use routelane::config::Language;

    pub fn assert_five_sections() {
        let shell = Shell::new(Language::Tr.texts());
        for section in [
            Section::Overview,
            Section::Rules,
            Section::Applications,
            Section::Connections,
            Section::Events,
        ] {
            shell.add_page(section, &gtk::Box::new(gtk::Orientation::Vertical, 0));
        }
        assert_eq!(shell.section(), Section::Overview);
        for section in [
            Section::Rules,
            Section::Applications,
            Section::Connections,
            Section::Events,
        ] {
            shell.select(section);
            assert_eq!(shell.section(), section);
        }
        assert_eq!(shell.stack.pages().n_items(), 5);
        assert_eq!(shell.primary.widget_name(), "routing-primary");
    }
}
