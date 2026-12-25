use crate::ui::{i18n::Texts, overview::Tone};
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabStyle {
    /// Icon beside the name.
    Wide,
    /// Icon above a small name, for narrow windows.
    Stacked,
    /// Icon only, when very large text leaves no room for names.
    Icons,
}

fn navigation_bar(stack: &gtk::Stack, texts: Texts, style: TabStyle) -> gtk::Box {
    let nav = gtk::Box::new(
        gtk::Orientation::Horizontal,
        if style == TabStyle::Stacked { 0 } else { 6 },
    );
    nav.set_halign(gtk::Align::Center);
    nav.set_widget_name(match style {
        TabStyle::Wide => "navigation-full",
        TabStyle::Stacked => "navigation-compact",
        TabStyle::Icons => "navigation-icons",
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
        let content = if style == TabStyle::Stacked {
            gtk::Box::new(gtk::Orientation::Vertical, 2)
        } else {
            gtk::Box::new(gtk::Orientation::Horizontal, 6)
        };
        content.append(&gtk::Image::from_icon_name(icon));
        if style != TabStyle::Icons {
            let name = gtk::Label::new(Some(label));
            if style == TabStyle::Stacked {
                name.add_css_class("caption");
            }
            content.append(&name);
        }
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .tooltip_text(label)
            .build();
        // Quiet tabs: only the current section carries a background.
        button.add_css_class("flat");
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndicatorColor {
    Success,
    Warning,
    Error,
    Dim,
}

/// Only verified, healthy routing pulses green; every other state is steady.
pub(crate) fn indicator_style(tone: Tone) -> (IndicatorColor, bool) {
    match tone {
        Tone::Good => (IndicatorColor::Success, true),
        Tone::Warning => (IndicatorColor::Warning, false),
        Tone::Error => (IndicatorColor::Error, false),
        Tone::Inactive | Tone::Unknown => (IndicatorColor::Dim, false),
    }
}

/// What the dot means, for its tooltip and screen readers. Green means the
/// local rules are verified, never that the internet is reachable.
pub(crate) fn indicator_description(tone: Tone, texts: Texts) -> &'static str {
    match tone {
        Tone::Good => texts.status_healthy,
        Tone::Warning => texts.status_degraded,
        Tone::Error => texts.status_failed,
        Tone::Inactive => texts.routing_inactive,
        Tone::Unknown => texts.ux.unknown,
    }
}

/// A small status dot next to the routing button in the header bar.
#[derive(Clone)]
pub struct StatusIndicator {
    pub area: gtk::DrawingArea,
    state: Rc<IndicatorState>,
}

struct IndicatorState {
    style: Cell<(IndicatorColor, bool)>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

impl IndicatorState {
    fn sync(&self, area: &gtk::DrawingArea) {
        let animate =
            self.style.get().1 && area.is_mapped() && area.settings().is_gtk_enable_animations();
        let mut tick = self.tick.borrow_mut();
        if animate {
            tick.get_or_insert_with(|| {
                area.add_tick_callback(|area, _| {
                    area.queue_draw();
                    glib::Continue(true)
                })
            });
        } else if let Some(id) = tick.take() {
            // An unmapped widget gets no more ticks to retire the callback.
            id.remove();
        }
        area.queue_draw();
    }
}

impl StatusIndicator {
    fn new() -> Self {
        let area = gtk::DrawingArea::builder()
            .content_width(12)
            .content_height(12)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Img)
            .build();
        area.set_widget_name("routing-indicator");
        let state = Rc::new(IndicatorState {
            style: Cell::new((IndicatorColor::Dim, false)),
            tick: RefCell::new(None),
        });
        let mapped = state.clone();
        area.connect_map(move |area| mapped.sync(area));
        let unmapped = state.clone();
        area.connect_unmap(move |area| unmapped.sync(area));
        let settings = area.settings();
        let weak = area.downgrade();
        let motion = state.clone();
        let handler = Cell::new(Some(settings.connect_gtk_enable_animations_notify(
            move |_| {
                if let Some(area) = weak.upgrade() {
                    motion.sync(&area);
                }
            },
        )));
        area.connect_destroy(move |_| {
            if let Some(handler) = handler.take() {
                settings.disconnect(handler);
            }
        });
        let shown = state.clone();
        area.set_draw_func(move |widget, cr, width, height| {
            let (color, _) = shown.style.get();
            let context = widget.style_context();
            let named = |name: &str, fallback: (f32, f32, f32)| {
                context
                    .lookup_color(name)
                    .unwrap_or_else(|| gtk::gdk::RGBA::new(fallback.0, fallback.1, fallback.2, 1.0))
            };
            let (rgba, alpha) = match color {
                IndicatorColor::Success => (named("success_color", (0.15, 0.64, 0.41)), 1.0),
                IndicatorColor::Warning => (named("warning_color", (0.80, 0.55, 0.0)), 1.0),
                IndicatorColor::Error => (named("error_color", (0.88, 0.11, 0.14)), 1.0),
                IndicatorColor::Dim => (context.color(), 0.35),
            };
            // A slow 2 s pulse between full and ~45 % opacity.
            let phase = if shown.tick.borrow().is_some() {
                let seconds = widget
                    .frame_clock()
                    .map_or(0.0, |clock| clock.frame_time() as f64 / 1_000_000.0);
                0.5 + 0.5 * (seconds * std::f64::consts::PI).sin()
            } else {
                1.0
            };
            let alpha = alpha * (0.45 + 0.55 * phase);
            let (cx, cy) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
            let radius = cx.min(cy) - 1.0;
            cr.set_source_rgba(
                f64::from(rgba.red()),
                f64::from(rgba.green()),
                f64::from(rgba.blue()),
                f64::from(rgba.alpha()) * alpha,
            );
            cr.arc(cx, cy, radius.max(1.0), 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        });
        Self { area, state }
    }

    pub fn set_state(&self, tone: Tone, description: &str) {
        self.state.style.set(indicator_style(tone));
        self.area.set_tooltip_text(Some(description));
        self.area
            .update_property(&[gtk::accessible::Property::Label(description)]);
        self.state.sync(&self.area);
    }

    #[cfg(test)]
    pub(crate) fn is_pulsing(&self) -> bool {
        self.state.tick.borrow().is_some()
    }
}

fn status_detail<'a>(title: &str, detail: &'a str) -> Option<&'a str> {
    (!detail.is_empty() && title != detail).then_some(detail)
}

#[derive(Clone)]
pub struct Shell {
    pub root: gtk::Box,
    pub status: adw::WindowTitle,
    pub indicator: StatusIndicator,
    detail_revealer: gtk::Revealer,
    detail: gtk::Label,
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
        let status = adw::WindowTitle::new("RouteLane", texts.ux.checking);
        let primary = gtk::Button::with_label(texts.ux.refresh);
        primary.set_widget_name("routing-primary");
        primary.set_valign(gtk::Align::Center);
        let detail = gtk::Label::new(None);
        detail.set_widget_name("status-detail");
        detail.add_css_class("dim-label");
        detail.set_wrap(true);
        detail.set_xalign(0.0);
        // No animation: the detail (e.g. an authorization hint) must be
        // readable the moment it applies.
        let detail_revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::None)
            .child(&detail)
            .build();
        detail_revealer.set_widget_name("status-detail-revealer");
        detail_revealer.set_visible(false);
        root.append(&detail_revealer);
        let stack = gtk::Stack::builder()
            .vexpand(true)
            .hexpand(true)
            .vhomogeneous(false)
            .hhomogeneous(false)
            .build();
        stack.set_widget_name("sections");
        // The same tabs in three widths. The squeezer shows the first one that
        // fits, so the tab bar never needs horizontal scrolling (libadwaita
        // 1.1 has no breakpoints).
        let navigation = adw::Squeezer::builder()
            .homogeneous(false)
            .transition_type(adw::SqueezerTransitionType::None)
            .build();
        navigation.set_widget_name("navigation");
        for style in [TabStyle::Wide, TabStyle::Stacked, TabStyle::Icons] {
            navigation.add(&navigation_bar(&stack, texts, style));
        }
        root.append(&navigation);
        root.append(&stack);
        Self {
            root,
            status,
            indicator: StatusIndicator::new(),
            detail_revealer,
            detail,
            primary,
            stack,
        }
    }

    pub fn set_status(&self, title: &str, detail: &str) {
        self.status.set_subtitle(title);
        let detail = status_detail(title, detail);
        self.detail.set_label(detail.unwrap_or_default());
        self.detail_revealer.set_reveal_child(detail.is_some());
        // A collapsed revealer still takes the box spacing; hide it instead.
        self.detail_revealer.set_visible(detail.is_some());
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
    /// Every section in tab order, for keyboard shortcuts.
    pub const SECTIONS: [Section; 5] = [
        Section::Overview,
        Section::Rules,
        Section::Applications,
        Section::Connections,
        Section::Events,
    ];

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

    #[test]
    fn only_verified_healthy_routing_pulses_green() {
        use crate::ui::overview::Tone;
        assert_eq!(indicator_style(Tone::Good), (IndicatorColor::Success, true));
        assert_eq!(
            indicator_style(Tone::Warning),
            (IndicatorColor::Warning, false)
        );
        assert_eq!(indicator_style(Tone::Error), (IndicatorColor::Error, false));
        for quiet in [Tone::Inactive, Tone::Unknown] {
            assert_eq!(
                indicator_style(quiet),
                (IndicatorColor::Dim, false),
                "{quiet:?}"
            );
        }
    }

    #[test]
    fn status_detail_is_shown_only_when_it_differs_from_the_title() {
        assert_eq!(status_detail("Inactive", "Inactive"), None);
        assert_eq!(status_detail("Inactive", ""), None, "nothing to show");
        assert_eq!(
            status_detail("Applying", "Authorization may be requested"),
            Some("Authorization may be requested")
        );
        assert_eq!(
            status_detail("Inactive", "Saved while inactive"),
            Some("Saved while inactive")
        );
    }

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
