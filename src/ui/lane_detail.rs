use super::{
    charts::{ChartMode, QuotaBar, UsageChart},
    controller::UiController,
    i18n::Texts,
    quota_dialog,
    usage_widgets::{format_gb, format_limit, reset_date},
};
use gtk4::{self as gtk, prelude::*};
use libadwaita::{self as adw, prelude::*};
use routelane::{
    domain::{Lane, Profile},
    usage::service::LaneUsage,
};
use std::{cell::RefCell, rc::Rc};

pub fn open(
    parent: &adw::ApplicationWindow,
    texts: Texts,
    lane: Lane,
    controller: Rc<UiController>,
    profile: Rc<RefCell<Profile>>,
    on_save: Rc<dyn Fn(Profile) -> bool>,
    on_edit: Rc<dyn Fn()>,
) {
    let window = adw::ApplicationWindow::builder()
        .title(&lane.name)
        .transient_for(parent)
        .modal(true)
        .default_width(660)
        .default_height(620)
        .build();
    window.set_widget_name("lane-detail");
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    let header = adw::HeaderBar::new();
    header.set_widget_name("lane-detail-header");
    header.set_title_widget(Some(&adw::WindowTitle::new(&lane.name, "")));
    let edit = gtk::Button::with_label(texts.ux.edit);
    edit.connect_clicked(move |_| on_edit());
    header.pack_start(&edit);
    let quota_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.append(&quota_box);
    let totals = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    totals.set_homogeneous(true);
    let download = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let upload = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    for total in [&download, &upload] {
        total.add_css_class("card");
        total.add_css_class("stat-card");
    }
    totals.append(&download);
    totals.append(&upload);
    body.append(&totals);
    let chart_title = gtk::Label::builder()
        .label(texts.usage.daily_usage)
        .xalign(0.0)
        .build();
    chart_title.add_css_class("heading");
    body.append(&chart_title);
    let modes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    modes.add_css_class("linked");
    let chart = Rc::new(UsageChart::new(texts.language));
    let period = gtk::ToggleButton::with_label(texts.usage.period);
    let seven = gtk::ToggleButton::with_label(texts.usage.last_seven_days);
    let live = gtk::ToggleButton::with_label(texts.usage.live_rate);
    seven.set_group(Some(&period));
    live.set_group(Some(&period));
    period.set_active(true);
    for (button, mode) in [
        (&period, ChartMode::Period),
        (&seven, ChartMode::LastSevenDays),
        (&live, ChartMode::LiveRate),
    ] {
        let chart = chart.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                chart.set_mode(mode);
            }
        });
        modes.append(button);
    }
    body.append(&modes);
    body.append(&chart.area);
    chart.legend.set_widget_name("lane-chart-legend");
    body.append(&chart.legend);
    chart.summary.set_widget_name("lane-chart-summary");
    body.append(&chart.summary);
    let note = gtk::Label::builder()
        .label(texts.dashboard.usage_note)
        .wrap(true)
        .xalign(0.0)
        .build();
    note.add_css_class("dim-label");
    body.append(&note);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&body)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&header);
    scroll.set_vexpand(true);
    content.append(&scroll);
    window.set_content(Some(&content));
    let lane_id = lane.id.clone();
    let rendered = std::cell::RefCell::new(None);
    let weak = window.downgrade();
    let weak_controller = Rc::downgrade(&controller);
    let update = Rc::new(move || {
        let (Some(window), Some(controller)) = (weak.upgrade(), weak_controller.upgrade()) else {
            return;
        };
        if !window.is_visible() {
            return;
        }
        let session = controller.session();
        let loading = session.usage_loading();
        let usage = session.lane_usage(&lane).cloned();
        let unavailable = !loading && usage.is_none();
        drop(session);
        let key = (usage.clone(), unavailable, loading);
        if rendered.borrow().as_ref() == Some(&key) {
            return;
        }
        *rendered.borrow_mut() = Some(key);
        while let Some(child) = quota_box.first_child() {
            quota_box.remove(&child);
        }
        if let Some(quota) = usage.as_ref().and_then(|u| u.quota.as_ref()) {
            let summary = texts
                .usage
                .used_summary
                .replace("{used}", &format_gb(quota.used_bytes, texts.language))
                .replace(
                    "{limit}",
                    &format_limit(quota.settings.limit_bytes, texts.language),
                );
            let summary = gtk::Label::builder()
                .label(&summary)
                .wrap(true)
                .xalign(0.0)
                .build();
            summary.add_css_class("heading");
            quota_box.append(&summary);
            quota_box.append(&QuotaBar::new(quota, texts.language).area);
            let remaining = texts
                .usage
                .remaining
                .replace(
                    "{left}",
                    &format_gb(
                        quota.settings.limit_bytes.saturating_sub(quota.used_bytes),
                        texts.language,
                    ),
                )
                .replace("{date}", &reset_date(quota.next_reset, texts.language))
                .replace("{warn}", &quota.settings.warn_percent.to_string());
            let remaining = gtk::Label::builder()
                .label(&remaining)
                .wrap(true)
                .xalign(0.0)
                .build();
            remaining.add_css_class("dim-label");
            quota_box.append(&remaining);
        }
        if usage.as_ref().is_some_and(|u| !u.available) {
            quota_box.append(&gtk::Label::new(Some(texts.usage.not_connected)));
        }
        let quota = gtk::Button::with_label(texts.usage.quota_open);
        quota.set_widget_name("quota-open");
        quota.set_halign(gtk::Align::Start);
        let parent = window.downgrade();
        let lane = lane.clone();
        let controller = controller.clone();
        let current_usage = usage.clone();
        let (profile, on_save) = (profile.clone(), on_save.clone());
        quota.connect_clicked(move |_| {
            if let Some(parent) = parent.upgrade() {
                quota_dialog::open(
                    &parent,
                    texts,
                    &lane,
                    current_usage.as_ref(),
                    controller.clone(),
                    profile.clone(),
                    on_save.clone(),
                );
            }
        });
        quota_box.append(&quota);
        totals.set_visible(usage.is_some());
        modes.set_sensitive(usage.is_some());
        let (rx, tx) = totals_for(usage.as_ref());
        let timeframe = if usage.as_ref().is_some_and(|u| u.quota.is_some()) {
            texts.usage.period
        } else {
            texts.usage.last_seven_days
        };
        for (label, name, bytes) in [
            (&download, texts.usage.download, rx),
            (&upload, texts.usage.upload, tx),
        ] {
            label.set_markup(&format!(
                "{name} ({})\n<span size=\"x-large\" weight=\"bold\">{} GB</span> · {}",
                timeframe.to_lowercase(),
                format_gb(bytes, texts.language),
                texts.usage.approximate
            ));
        }
        chart.update(usage);
        if unavailable {
            chart.summary.set_label(texts.dashboard.usage_unavailable);
        } else if loading {
            chart.summary.set_label(texts.dashboard.usage_loading);
        }
    });
    let weak_update = Rc::downgrade(&update);
    controller.connect_changed(Rc::new(move || {
        if let Some(update) = weak_update.upgrade() {
            update();
        }
    }));
    // The close handler owns the view callback only until this detail closes.
    let keep_update = std::cell::RefCell::new(Some(update.clone()));
    window.connect_close_request(move |_| {
        keep_update.borrow_mut().take();
        glib::signal::Inhibit(false)
    });
    let keys = gtk::EventControllerKey::new();
    let weak = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            if let Some(window) = weak.upgrade() {
                window.close();
            }
            glib::signal::Inhibit(true)
        } else {
            glib::signal::Inhibit(false)
        }
    });
    window.add_controller(&keys);
    window.present();
    update();
    controller.refresh_usage(Some(lane_id.clone()));
    controller.poll_usage(&window, Some(lane_id));
}

fn totals_for(usage: Option<&LaneUsage>) -> (u64, u64) {
    usage.map_or((0, 0), |usage| {
        if let Some(quota) = &usage.quota {
            return (quota.measured.rx, quota.measured.tx);
        }
        usage
            .daily
            .iter()
            .fold((0u64, 0u64), |(rx, tx), (_, value)| {
                (rx.saturating_add(value.rx), tx.saturating_add(value.tx))
            })
    })
}
