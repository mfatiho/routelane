//! The few looks stock Adwaita classes do not cover. Colours come from the
//! theme, so light, dark and high-contrast sessions keep working.
use gtk4 as gtk;
use libadwaita as adw;

const CSS: &str = "
.role-badge {
  border-radius: 99px;
  padding: 2px 10px;
  font-size: smaller;
  background-color: alpha(currentColor, 0.1);
}
.stat-card {
  padding: 12px;
}
";

/// The widest a page's content gets; every section shares one column.
const CONTENT_WIDTH: i32 = 860;

/// Where the icons are before they are installed.
#[cfg(debug_assertions)]
pub const SOURCE_ICONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons");

pub fn install() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    #[cfg(debug_assertions)]
    gtk::IconTheme::for_display(&display).add_search_path(SOURCE_ICONS);
    let provider = gtk::CssProvider::new();
    provider.load_from_data(CSS.as_bytes());
    gtk::StyleContext::add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub fn content_clamp(child: &impl glib::IsA<gtk::Widget>) -> adw::Clamp {
    adw::Clamp::builder()
        .maximum_size(CONTENT_WIDTH)
        .tightening_threshold(600)
        .child(child)
        .build()
}

/// A short state next to a name, such as a connection's role.
pub fn badge(text: &str) -> gtk::Label {
    use gtk::prelude::*;
    let label = gtk::Label::new(Some(text));
    label.set_valign(gtk::Align::Center);
    label.add_css_class("role-badge");
    label
}
