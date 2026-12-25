//! The Rules page switches for sites that a rule sends to a connection. They
//! only edit the profile; activation asks as always.

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use routelane::domain::{Profile, RoutingPolicy};

use crate::ui::i18n::Texts;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteOption {
    /// New addresses of a site join its rule.
    AutomaticAddresses,
    /// A site's name is asked only on the connection of its rule.
    RuleDns,
}

impl SiteOption {
    pub fn set(self, routing: &mut RoutingPolicy, enabled: bool) {
        match self {
            Self::AutomaticAddresses => routing.automatic_addresses = enabled,
            Self::RuleDns => routing.rule_dns = enabled,
        }
    }
}

pub struct SiteOptions {
    pub root: adw::PreferencesGroup,
    automatic_addresses: gtk::Switch,
    rule_dns: gtk::Switch,
    rule_dns_row: adw::ActionRow,
    /// Set while the saved values are shown, so that is not taken for a click.
    updating: Rc<Cell<bool>>,
    texts: Texts,
}

impl SiteOptions {
    pub fn new(texts: Texts) -> Self {
        let root = adw::PreferencesGroup::new();
        let row = |name: &str, title: &str, hint: &str| {
            let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
            switch.set_widget_name(name);
            switch.update_property(&[gtk::accessible::Property::Label(title)]);
            let row = adw::ActionRow::builder()
                .title(title)
                .subtitle(hint)
                .subtitle_lines(0)
                .activatable_widget(&switch)
                .build();
            row.add_suffix(&switch);
            root.add(&row);
            (switch, row)
        };
        let (automatic_addresses, _) = row(
            "automatic-addresses",
            texts.ux.automatic_addresses,
            texts.ux.automatic_addresses_hint,
        );
        let (rule_dns, rule_dns_row) = row("rule-dns", texts.ux.rule_dns, texts.ux.rule_dns_hint);
        Self {
            root,
            automatic_addresses,
            rule_dns,
            rule_dns_row,
            updating: Rc::default(),
            texts,
        }
    }

    pub fn connect_changed(&self, changed: impl Fn(SiteOption, bool) + 'static) {
        let changed = Rc::new(changed);
        for (switch, option) in [
            (&self.automatic_addresses, SiteOption::AutomaticAddresses),
            (&self.rule_dns, SiteOption::RuleDns),
        ] {
            let updating = self.updating.clone();
            let changed = Rc::clone(&changed);
            switch.connect_state_set(move |_, enabled| {
                if !updating.get() {
                    changed(option, enabled);
                }
                gtk::glib::signal::Inhibit(false)
            });
        }
    }

    /// Shown only while a rule sends a site to a connection; without one the
    /// settings would do nothing. `local_resolver`: whether the programs on
    /// this computer ask systemd-resolved.
    pub fn update(&self, profile: &Profile, editable: bool, local_resolver: bool) {
        self.root
            .set_visible(profile.rules.iter().any(|rule| rule.routes_site()));
        self.root.set_sensitive(editable);
        // A saved setting can always be turned off.
        self.rule_dns_row
            .set_sensitive(local_resolver || profile.routing.rule_dns);
        self.rule_dns_row.set_subtitle(if local_resolver {
            self.texts.ux.rule_dns_hint
        } else {
            self.texts.ux.rule_dns_unavailable
        });
        self.updating.set(true);
        self.automatic_addresses
            .set_active(profile.routing.automatic_addresses);
        self.rule_dns.set_active(profile.routing.rule_dns);
        self.updating.set(false);
    }
}
