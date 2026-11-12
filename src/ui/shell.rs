use crate::ui::{i18n::Texts, overview::Tone};
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use std::{cell::Cell, rc::Rc};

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
    style: Rc<Cell<(IndicatorColor, bool)>>,
    pulsing: Rc<Cell<bool>>,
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
        let style = Rc::new(Cell::new((IndicatorColor::Dim, false)));
        let shown = style.clone();
        area.set_draw_func(move |widget, cr, width, height| {
            let (color, pulse) = shown.get();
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
            let phase = if pulse && animations_enabled() {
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
        Self {
            area,
            style,
            pulsing: Rc::new(Cell::new(false)),
        }
    }

    pub fn set_state(&self, tone: Tone, description: &str) {
        let style = indicator_style(tone);
        self.style.set(style);
        self.area.set_tooltip_text(Some(description));
        self.area
            .update_property(&[gtk::accessible::Property::Label(description)]);
        let animate = style.1 && animations_enabled();
        if animate && !self.pulsing.replace(true) {
            // Ticks run only while the window is drawn: a hidden window costs nothing.
            let pulsing = self.pulsing.clone();
            let style = self.style.clone();
            self.area.add_tick_callback(move |area, _| {
                if pulsing.get() && style.get().1 {
                    area.queue_draw();
                    glib::Continue(true)
                } else {
                    pulsing.set(false);
                    glib::Continue(false)
                }
            });
        } else if !animate {
            self.pulsing.set(false);
        }
        self.area.queue_draw();
    }

    #[cfg(test)]
    pub(crate) fn is_pulsing(&self) -> bool {
        self.pulsing.get()
    }
}

/// Honours the desktop's "reduce animation" setting.
fn animations_enabled() -> bool {
    gtk::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations())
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
