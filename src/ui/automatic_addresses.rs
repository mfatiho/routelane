//! The Rules page switch that lets routed sites keep working after they change
//! addresses. It only edits the profile; activation asks as always.

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use routelane::domain::Profile;

use crate::ui::i18n::Texts;

pub struct AutomaticAddresses {
    pub root: adw::PreferencesGroup,
    switch: gtk::Switch,
    /// Set while the saved value is shown, so that is not taken for a click.
    updating: Rc<Cell<bool>>,
}

impl AutomaticAddresses {
    pub fn new(texts: Texts) -> Self {
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        switch.set_widget_name("automatic-addresses");
        switch.update_property(&[gtk::accessible::Property::Label(
            texts.ux.automatic_addresses,
        )]);
        let row = adw::ActionRow::builder()
            .title(texts.ux.automatic_addresses)
            .subtitle(texts.ux.automatic_addresses_hint)
            .subtitle_lines(0)
            .activatable_widget(&switch)
            .build();
        row.add_suffix(&switch);
        let root = adw::PreferencesGroup::new();
        root.add(&row);
        Self {
            root,
            switch,
            updating: Rc::default(),
        }
    }

    pub fn connect_changed(&self, changed: impl Fn(bool) + 'static) {
        let updating = self.updating.clone();
        self.switch.connect_state_set(move |_, enabled| {
            if !updating.get() {
                changed(enabled);
            }
            gtk::glib::signal::Inhibit(false)
        });
    }

    /// Shown only while a rule sends a site to a connection; without one the
    /// setting would do nothing.
    pub fn update(&self, profile: &Profile, editable: bool) {
        self.root
            .set_visible(profile.rules.iter().any(|rule| rule.routes_site()));
        self.root.set_sensitive(editable);
        self.updating.set(true);
        self.switch.set_active(profile.routing.automatic_addresses);
        self.updating.set(false);
    }
}
