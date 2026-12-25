use crate::ui::i18n::LanguageTexts;
use gtk4::{self as gtk, prelude::*};
use routelane::{
    config::Language,
    usage::{
        calendar::{local_date, local_midnight},
        service::{LaneUsage, QuotaStatus},
        LocalDate,
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn decimal(value: f64, language: Language) -> String {
    let value = format!("{value:.1}");
    if language == Language::Tr {
        value.replace('.', ",")
    } else {
        value
    }
}
/// GTK 0.5 uses Inhibit for output and Option<Result<f64, ()>> for input.
pub fn localize_spin_button(spin: &gtk::SpinButton, language: Language) {
    fn output(spin: &gtk::SpinButton, language: Language) {
        let value = format!("{:.*}", spin.digits() as usize, spin.value());
        spin.set_text(&if language == Language::Tr {
            value.replace('.', ",")
        } else {
            value
        });
    }
    // Let both separators reach our input handler, regardless of the process locale.
    spin.set_numeric(false);
    spin.connect_output(move |spin| {
        output(spin, language);
        glib::signal::Inhibit(true)
    });
    spin.connect_input(|spin| {
        Some(
            spin.text()
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .ok_or(()),
        )
    });
    output(spin, language);
}

pub fn format_gb(bytes: u64, language: Language) -> String {
    decimal(bytes as f64 / 1e9, language)
}
pub fn format_rate(bytes_per_second: u64, language: Language) -> String {
    if bytes_per_second >= 1_000_000 {
        format!("{} MB/s", decimal(bytes_per_second as f64 / 1e6, language))
    } else {
        format!("{} kB/s", decimal(bytes_per_second as f64 / 1e3, language))
    }
}
pub fn format_limit(bytes: u64, language: Language) -> String {
    let value = format_gb(bytes, language);
    value
        .trim_end_matches(if language == Language::Tr { ",0" } else { ".0" })
        .to_owned()
}
pub fn format_bytes(bytes: u64, language: Language) -> String {
    if bytes >= 1_000_000_000 {
        format!("{} GB", format_gb(bytes, language))
    } else if bytes >= 1_000_000 {
        format!("{} MB", format_limit(bytes.saturating_mul(1000), language))
    } else {
        format!(
            "{} kB",
            format_limit(bytes.saturating_mul(1_000_000), language)
        )
    }
}
/// "1 – 9 Kasım 2026", "28 Ekim – 3 Kasım 2026"; the year once when shared.
pub fn date_range(start: LocalDate, end: LocalDate, language: Language) -> String {
    let month = |date: LocalDate| {
        language.texts().usage.months[usize::from(date.month.saturating_sub(1)).min(11)]
    };
    let last = format!("{} {} {}", end.day, month(end), end.year);
    if start == end {
        last
    } else if start.year != end.year {
        format!("{} {} {} – {last}", start.day, month(start), start.year)
    } else if start.month != end.month {
        format!("{} {} – {last}", start.day, month(start))
    } else {
        format!("{} – {last}", start.day)
    }
}
pub fn reset_date(date: LocalDate, language: Language) -> String {
    format!(
        "{} {}",
        date.day,
        language.texts().usage.reset_months[usize::from(date.month.saturating_sub(1)).min(11)]
    )
}
/// Calendar-day counting at noon avoids DST days being 23 or 25 hours long.
pub fn daily_limit(quota: &QuotaStatus, today: LocalDate) -> f64 {
    let mut date = today;
    let mut days = 0;
    while date < quota.next_reset && days < 32 {
        days += 1;
        date = local_date(local_midnight(date) + 36 * 3600);
    }
    quota.settings.limit_bytes.saturating_sub(quota.used_bytes) as f64 / f64::from(days.max(1))
}

fn theme_color(widget: &gtk::DrawingArea, name: &str, fallback: (f32, f32, f32)) -> gtk::gdk::RGBA {
    widget
        .style_context()
        .lookup_color(name)
        .unwrap_or_else(|| gtk::gdk::RGBA::new(fallback.0, fallback.1, fallback.2, 1.0))
}

fn set_color(cr: &gtk::cairo::Context, color: gtk::gdk::RGBA, alpha: f64) {
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()) * alpha,
    );
}

/// A bar with rounded ends, whatever its width.
fn rounded_bar(cr: &gtk::cairo::Context, width: f64, height: f64) {
    use std::f64::consts::PI;
    let radius = (height / 2.0).min(width / 2.0);
    cr.new_sub_path();
    cr.arc(width - radius, radius, radius, -PI / 2.0, PI / 2.0);
    cr.arc(radius, radius, radius, PI / 2.0, 3.0 * PI / 2.0);
    cr.close_path();
}

fn chart_limit(lane: &LaneUsage, mode: ChartMode) -> Option<f64> {
    lane.quota
        .as_ref()
        .filter(|quota| mode == ChartMode::Period && quota.settings.enabled)
        .zip(lane.daily.last())
        .map(|(quota, (today, _))| daily_limit(quota, *today))
}

pub struct QuotaBar {
    pub area: gtk::DrawingArea,
}
impl QuotaBar {
    pub fn new(quota: &QuotaStatus, language: Language) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_width(120);
        area.set_content_height(8);
        area.set_hexpand(true);
        let fraction = quota.used_bytes as f64 / quota.settings.limit_bytes.max(1) as f64;
        let warn = f64::from(quota.settings.warn_percent) / 100.0;
        let label = language
            .texts()
            .usage
            .quota_badge
            .replace("{percent}", &(fraction * 100.0).round().to_string());
        area.update_property(&[gtk::accessible::Property::Label(&label)]);
        area.set_draw_func(move |widget, cr: &gtk::cairo::Context, width, height| {
            let foreground = widget.style_context().color();
            set_color(cr, foreground, 0.15);
            rounded_bar(cr, width as f64, height as f64);
            let _ = cr.fill();
            if fraction >= 1.0 {
                set_color(
                    cr,
                    theme_color(widget, "error_color", (0.88, 0.18, 0.18)),
                    1.0,
                );
            } else {
                set_color(
                    cr,
                    theme_color(widget, "accent_bg_color", (0.20, 0.50, 0.85)),
                    1.0,
                );
            }
            rounded_bar(cr, width as f64 * fraction.clamp(0.0, 1.0), height as f64);
            let _ = cr.fill();
            set_color(cr, foreground, 0.8);
            cr.set_line_width(2.0);
            cr.move_to(width as f64 * warn, 0.0);
            cr.line_to(width as f64 * warn, height as f64);
            let _ = cr.stroke();
        });
        Self { area }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChartMode {
    Period,
    LastSevenDays,
    LiveRate,
}
pub struct UsageChart {
    pub area: gtk::DrawingArea,
    pub summary: gtk::Label,
    pub legend: gtk::Label,
    data: Rc<RefCell<Option<LaneUsage>>>,
    mode: Rc<Cell<ChartMode>>,
    language: Language,
}
impl UsageChart {
    pub fn new(language: Language) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_width(320);
        area.set_content_height(200);
        area.set_hexpand(true);
        let data = Rc::new(RefCell::new(None::<LaneUsage>));
        let mode = Rc::new(Cell::new(ChartMode::Period));
        let legend = gtk::Label::builder()
            .label(language.texts().ux.chart_legend)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .visible(false)
            .build();
        legend.add_css_class("dim-label");
        let chart = Self {
            legend,
            summary: gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build(),
            area,
            data,
            mode,
            language,
        };
        let data = chart.data.clone();
        let mode = chart.mode.clone();
        chart
            .area
            .set_draw_func(move |widget, cr: &gtk::cairo::Context, width, height| {
                let data = data.borrow();
                let Some(lane) = data.as_ref() else {
                    return;
                };
                let width = (width - 24).max(1) as f64;
                let height = (height - 32).max(1) as f64;
                cr.translate(12.0, 8.0);
                let foreground = widget.style_context().color();
                set_color(cr, foreground, 0.25);
                cr.move_to(0.0, height);
                cr.line_to(width, height);
                let _ = cr.stroke();
                if mode.get() == ChartMode::LiveRate {
                    let max = lane
                        .recent_rates
                        .iter()
                        .map(|v| v.rx_per_second.max(v.tx_per_second))
                        .max()
                        .unwrap_or(1)
                        .max(1) as f64;
                    for download in [true, false] {
                        if download {
                            set_color(
                                cr,
                                theme_color(widget, "accent_bg_color", (0.2, 0.5, 0.85)),
                                1.0,
                            );
                        } else {
                            set_color(
                                cr,
                                theme_color(widget, "success_color", (0.2, 0.7, 0.4)),
                                1.0,
                            );
                        }
                        cr.set_line_width(2.0);
                        for (i, value) in lane.recent_rates.iter().enumerate() {
                            let value = if download {
                                value.rx_per_second
                            } else {
                                value.tx_per_second
                            };
                            let x = i as f64 / 59.0 * width;
                            let y = height - value as f64 / max * height;
                            if i == 0 {
                                cr.move_to(x, y);
                            } else {
                                cr.line_to(x, y);
                            }
                        }
                        let _ = cr.stroke();
                    }
                    set_color(cr, foreground, 0.8);
                    if let Some(rate) = &lane.rate {
                        cr.move_to(0.0, height + 18.0);
                        let _ = cr.show_text(&format!(
                            "↓ {}  ↑ {}",
                            format_rate(rate.rx_per_second, language),
                            format_rate(rate.tx_per_second, language)
                        ));
                    }
                    return;
                }
                let daily = if mode.get() == ChartMode::LastSevenDays {
                    &lane.daily[lane.daily.len().saturating_sub(7)..]
                } else {
                    &lane.daily[..]
                };
                let limit = chart_limit(lane, mode.get());
                let max = daily
                    .iter()
                    .map(|(_, v)| v.rx.saturating_add(v.tx) as f64)
                    .fold(limit.unwrap_or(1.0).max(1.0), f64::max);
                let step = width / daily.len().max(1) as f64;
                for (i, (date, value)) in daily.iter().enumerate() {
                    let total = value.rx.saturating_add(value.tx) as f64;
                    // Thin bars stay bars when there are only a few days.
                    let bar = (step - 4.0).clamp(1.0, 36.0);
                    let x = i as f64 * step + (step - bar) / 2.0;
                    let h = total / max * height;
                    set_color(
                        cr,
                        theme_color(widget, "accent_bg_color", (0.2, 0.5, 0.85)),
                        1.0,
                    );
                    cr.rectangle(x, height - h, bar, h);
                    let _ = cr.fill();
                    // Only the part above the daily share stands out.
                    if let Some(limit) = limit.filter(|limit| total > *limit) {
                        set_color(
                            cr,
                            theme_color(widget, "warning_bg_color", (0.9, 0.6, 0.12)),
                            1.0,
                        );
                        cr.rectangle(x, height - h, bar, h - limit / max * height);
                        let _ = cr.fill();
                    }
                    set_color(cr, foreground, 0.8);
                    let day = date.day.to_string();
                    let half = cr.text_extents(&day).map_or(0.0, |text| text.width() / 2.0);
                    cr.move_to(x + bar / 2.0 - half, height + 18.0);
                    let _ = cr.show_text(&day);
                }
                if let Some(limit) = limit {
                    set_color(
                        cr,
                        theme_color(widget, "error_color", (0.8, 0.25, 0.2)),
                        1.0,
                    );
                    cr.set_dash(&[5.0, 4.0], 0.0);
                    let y = height - limit / max * height;
                    cr.move_to(0.0, y);
                    cr.line_to(width, y);
                    let _ = cr.stroke();
                }
            });
        chart.update_label();
        chart
    }
    pub fn update(&self, lane: Option<LaneUsage>) {
        *self.data.borrow_mut() = lane;
        self.update_label();
        self.area.queue_draw();
    }
    pub fn set_mode(&self, mode: ChartMode) {
        self.mode.set(mode);
        self.update_label();
        self.area.queue_draw();
    }
    fn update_label(&self) {
        let texts = self.language.texts().usage;
        let data = self.data.borrow();
        self.legend.set_visible(
            data.as_ref()
                .and_then(|lane| chart_limit(lane, self.mode.get()))
                .is_some(),
        );
        let peak = data.as_ref().and_then(|lane| {
            let values = if self.mode.get() == ChartMode::LastSevenDays {
                &lane.daily[lane.daily.len().saturating_sub(7)..]
            } else {
                &lane.daily[..]
            };
            values.iter().max_by_key(|(_, v)| v.rx.saturating_add(v.tx))
        });
        let label = if self.mode.get() == ChartMode::LiveRate {
            texts.rate_chart_label.to_owned()
        } else {
            texts
                .chart_label
                .replace(
                    "{day}",
                    &peak.map_or_else(
                        || "—".into(),
                        |(day, _)| date_range(*day, *day, self.language),
                    ),
                )
                .replace(
                    "{value}",
                    &format_gb(
                        peak.map_or(0, |(_, v)| v.rx.saturating_add(v.tx)),
                        self.language,
                    ),
                )
        };
        self.area
            .update_property(&[gtk::accessible::Property::Label(&label)]);
        let caption = if self.mode.get() == ChartMode::LiveRate {
            label.clone()
        } else if let Some(lane) = data.as_ref().filter(|lane| !lane.daily.is_empty()) {
            let values = if self.mode.get() == ChartMode::LastSevenDays {
                &lane.daily[lane.daily.len().saturating_sub(7)..]
            } else {
                &lane.daily[..]
            };
            self.language
                .texts()
                .dashboard
                .history_summary
                .replace(
                    "{range}",
                    &date_range(values[0].0, values[values.len() - 1].0, self.language),
                )
                .replace(
                    "{value}",
                    &format_bytes(
                        peak.map_or(0, |(_, v)| v.rx.saturating_add(v.tx)),
                        self.language,
                    ),
                )
        } else {
            self.language.texts().dashboard.usage_empty.into()
        };
        self.summary.set_label(&caption);
        self.area.set_tooltip_text(Some(&label));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use routelane::config::Language;
    #[test]
    fn gigabytes_use_one_decimal_and_locale_separator() {
        assert_eq!(format_gb(12_400_000_000, Language::Tr), "12,4");
        assert_eq!(format_gb(12_400_000_000, Language::En), "12.4");
        assert_eq!(format_rate(1_800_000, Language::Tr), "1,8 MB/s");
    }
    #[test]
    fn chart_dates_read_like_dates_in_both_languages() {
        let range = |start, end, language| {
            date_range(
                LocalDate::parse(start).unwrap(),
                LocalDate::parse(end).unwrap(),
                language,
            )
        };
        for (start, end, tr, en) in [
            (
                "2026-11-01",
                "2026-11-09",
                "1 – 9 Kasım 2026",
                "1 – 9 November 2026",
            ),
            (
                "2026-10-28",
                "2026-11-03",
                "28 Ekim – 3 Kasım 2026",
                "28 October – 3 November 2026",
            ),
            (
                "2026-12-29",
                "2027-01-04",
                "29 Aralık 2026 – 4 Ocak 2027",
                "29 December 2026 – 4 January 2027",
            ),
            (
                "2026-11-09",
                "2026-11-09",
                "9 Kasım 2026",
                "9 November 2026",
            ),
        ] {
            assert_eq!(range(start, end, Language::Tr), tr);
            assert_eq!(range(start, end, Language::En), en);
        }
    }
    #[test]
    fn daily_limit_line_is_remaining_over_remaining_days() {
        use routelane::usage::{quota::LaneQuota, service::QuotaStatus, LocalDate, UsageTotals};
        let q = QuotaStatus {
            settings: LaneQuota {
                enabled: true,
                limit_bytes: 20_000_000_000,
                reset_day: 1,
                warn_percent: 80,
            },
            period_start: LocalDate::parse("2026-11-01").unwrap(),
            next_reset: LocalDate::parse("2026-12-01").unwrap(),
            used_bytes: 12_400_000_000,
            measured: UsageTotals {
                rx: 11_100_000_000,
                tx: 1_300_000_000,
            },
        };
        let today = LocalDate::parse("2026-11-09").unwrap();
        assert!((daily_limit(&q, today) / 1e9 - 0.345).abs() < 0.001);
        let mut lane = LaneUsage {
            lane_id: "vinn".into(),
            interface: "usb0".into(),
            available: true,
            today: Default::default(),
            quota: Some(q.clone()),
            daily: vec![(today, Default::default())],
            rate: None,
            recent_rates: vec![],
        };
        assert_eq!(
            chart_limit(&lane, ChartMode::Period),
            Some(daily_limit(&q, today))
        );
        assert_eq!(chart_limit(&lane, ChartMode::LastSevenDays), None);
        assert_eq!(chart_limit(&lane, ChartMode::LiveRate), None);
        lane.quota.as_mut().unwrap().settings.enabled = false;
        assert_eq!(chart_limit(&lane, ChartMode::Period), None);
        lane.quota.as_mut().unwrap().settings.enabled = true;
        lane.daily.clear();
        assert_eq!(chart_limit(&lane, ChartMode::Period), None);
        lane.quota = None;
        assert_eq!(chart_limit(&lane, ChartMode::Period), None);
        let full = QuotaStatus {
            used_bytes: 21_000_000_000,
            ..q
        };
        assert_eq!(daily_limit(&full, today), 0.0);
    }
}
