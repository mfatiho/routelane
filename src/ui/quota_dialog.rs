use super::{controller::UiController, form::Form, i18n::Texts};
use gtk4::{self as gtk, prelude::*};
use libadwaita as adw;
use routelane::{
    domain::{Lane, Profile},
    usage::{
        quota::{LaneQuota, DEFAULT_STOP_PERCENT},
        service::LaneUsage,
    },
};
use std::{cell::RefCell, rc::Rc};

pub fn open(
    parent: &adw::ApplicationWindow,
    texts: Texts,
    lane: &Lane,
    usage: Option<&LaneUsage>,
    controller: Rc<UiController>,
    profile: Rc<RefCell<Profile>>,
    on_save: Rc<dyn Fn(Profile) -> bool>,
) {
    let form = Form::new(parent, texts.usage.quota_open, texts);
    let quota = usage.and_then(|usage| usage.quota.as_ref());
    let enabled = gtk::Switch::builder()
        .active(quota.is_some_and(|q| q.settings.enabled))
        .build();
    enabled.set_widget_name("quota-enabled");
    form.switch(texts.usage.quota_enabled, &enabled);
    let may_stop = profile.borrow().routing.quota_stop.contains(&lane.id);
    let spin = |name: &str, label: &str, min, max, step, value, digits| {
        let spin = gtk::SpinButton::with_range(min, max, step);
        spin.set_digits(digits);
        spin.set_value(value);
        super::usage_widgets::localize_spin_button(&spin, texts.language);
        spin.set_widget_name(name);
        form.field(label, &spin);
        spin
    };
    let limit = spin(
        "quota-limit",
        texts.usage.quota_limit,
        0.1,
        u64::MAX as f64 / 1e9,
        0.1,
        quota.map_or(20.0, |q| q.settings.limit_bytes as f64 / 1e9),
        1,
    );
    let reset = spin(
        "quota-reset-day",
        texts.usage.quota_reset_day,
        1.0,
        31.0,
        1.0,
        quota.map_or(1.0, |q| f64::from(q.settings.reset_day)),
        0,
    );
    let warn = spin(
        "quota-warn",
        texts.usage.quota_warn,
        1.0,
        99.0,
        1.0,
        quota.map_or(80.0, |q| f64::from(q.settings.warn_percent)),
        0,
    );
    let stop = gtk::Switch::builder().active(may_stop).build();
    stop.set_widget_name("quota-stop");
    form.switch(texts.usage.quota_stop, &stop);
    form.note(texts.usage.quota_stop_hint);
    let stop_percent = spin(
        "quota-stop-percent",
        texts.usage.quota_stop_percent,
        50.0,
        100.0,
        1.0,
        quota.map_or(f64::from(DEFAULT_STOP_PERCENT), |q| {
            f64::from(q.settings.stop_percent)
        }),
        0,
    );
    // Only offered while the user's choice for this period holds.
    let period = quota.map(|q| q.period_start);
    let anyway = quota
        .and_then(|q| q.settings.use_anyway)
        .filter(|chosen| Some(*chosen) == period)
        .map(|_| {
            let anyway = gtk::Switch::builder().active(true).build();
            anyway.set_widget_name("quota-anyway");
            form.switch(texts.usage.quota_anyway, &anyway);
            anyway
        });
    let original_used = quota.map_or(0, |q| q.used_bytes);
    let used = spin(
        "quota-used",
        texts.usage.quota_used,
        0.0,
        u64::MAX as f64 / 1e9,
        0.1,
        original_used as f64 / 1e9,
        1,
    );
    // Preserve exact daemon bytes when the one-decimal display was not edited.
    let original_used_text = used.text().to_string();
    let sensitivity = {
        let fields = [limit.clone(), reset.clone(), warn.clone(), used.clone()];
        let (enabled, stop) = (enabled.clone(), stop.clone());
        let (stop_percent, anyway) = (stop_percent.clone(), anyway.clone());
        move || {
            for field in &fields {
                field.set_sensitive(enabled.is_active());
            }
            stop.set_sensitive(enabled.is_active());
            let stops = enabled.is_active() && stop.is_active();
            stop_percent.set_sensitive(stops);
            if let Some(anyway) = &anyway {
                anyway.set_sensitive(stops);
            }
        }
    };
    sensitivity();
    for switch in [&enabled, &stop] {
        let sensitivity = sensitivity.clone();
        switch.connect_active_notify(move |_| sensitivity());
    }
    if std::path::Path::new("/sys/class/net")
        .join(lane.interface.as_str())
        .join("wireless")
        .is_dir()
    {
        form.note(texts.usage.wifi_note);
    }
    form.note(texts.usage.quota_note);
    form.submit.set_widget_name("quota-save");
    let lane_id = lane.id.clone();
    let form_copy = form.clone();
    let handler = form.submit.connect_clicked(move |_| {
        if !form_copy.begin_submit() {
            return;
        }
        let parse = |field: &gtk::SpinButton| field.text().trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite());
        let values = [parse(&limit), parse(&reset), parse(&warn), parse(&used), parse(&stop_percent)];
        if enabled.is_active() && !matches!(values, [Some(l), Some(r), Some(w), Some(u), Some(s)]
            if l >= 0.1 && l < u64::MAX as f64 / 1e9 && (1.0..=31.0).contains(&r) && r.fract() == 0.0 && (1.0..=99.0).contains(&w) && w.fract() == 0.0 && (50.0..=100.0).contains(&s) && s.fract() == 0.0 && u >= 0.0 && u < u64::MAX as f64 / 1e9) {
            form_copy.error(texts.usage.quota_invalid, &limit);
            return;
        }
        let quota = LaneQuota {
            enabled: true,
            limit_bytes: (values[0].unwrap_or(20.0) * 1e9).round() as u64,
            reset_day: values[1].unwrap_or(1.0) as u8,
            warn_percent: values[2].unwrap_or(80.0) as u8,
            stop_percent: values[4].unwrap_or(f64::from(DEFAULT_STOP_PERCENT)) as u8,
            use_anyway: period.filter(|_| anyway.as_ref().is_some_and(gtk::Switch::is_active)),
        };
        if enabled.is_active() && quota.validate().is_err() {
            form_copy.error(texts.usage.quota_invalid, &limit);
            return;
        }
        let new_used = (values[3].unwrap_or(0.0) * 1e9).round() as u64;
        let correction = enabled.is_active() && used.text().as_str() != original_used_text && new_used != original_used;
        // The permission is part of the profile; without a quota it does nothing.
        let permission = (enabled.is_active() && stop.is_active() != may_stop)
            .then(|| (stop.is_active(), profile.clone(), on_save.clone()));
        let permission_lane = lane_id.clone();
        let request_failed = texts.ux.request_failed;
        let pending_form = form_copy.clone();
        let focus = limit.clone();
        if !controller.save_quota(
            lane_id.clone(),
            enabled.is_active().then_some(quota),
            correction.then_some(new_used),
            Box::new(move |result| match result {
                Ok(()) => {
                    let Some((allowed, profile, on_save)) = permission else {
                        return pending_form.dialog.close();
                    };
                    // The reply is still being handled.
                    gtk::glib::idle_add_local_once(move || {
                        let mut candidate = profile.borrow().clone();
                        let stops = &mut candidate.routing.quota_stop;
                        if allowed {
                            stops.insert(permission_lane);
                        } else {
                            stops.remove(&permission_lane);
                        }
                        if on_save(candidate) {
                            pending_form.dialog.close();
                        } else {
                            pending_form.error(request_failed, &focus);
                        }
                    });
                }
                Err(error) => pending_form.error(&error.message, &focus),
            }),
        ) {
            form_copy.error(texts.ux.request_failed, &limit);
        }
    });
    form.disconnect_on_close(handler);
    form.dialog.present();
}
