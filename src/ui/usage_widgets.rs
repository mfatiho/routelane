use crate::ui::i18n::LanguageTexts;
use gtk4::{self as gtk, prelude::*};
use routelane::{
    config::Language,
    usage::{
        calendar::{local_date, local_midnight},
        service::QuotaStatus,
        LocalDate,
    },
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
        format!(
            "{} kB/s",
            format_limit(bytes_per_second.saturating_mul(1_000_000), language)
        )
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

/// "0,5 GB": every value of one axis in the unit of its largest one.
pub fn axis_label(value: f64, top: f64, per_second: bool, language: Language) -> String {
    let (unit, name) = if top >= 1e9 {
        (1e9, "GB")
    } else if top >= 1e6 {
        (1e6, "MB")
    } else {
        (1e3, "kB")
    };
    let number = format!("{:.2}", value / unit);
    let number = number.trim_end_matches('0').trim_end_matches('.');
    let number = if language == Language::Tr {
        number.replace('.', ",")
    } else {
        number.to_owned()
    };
    if value <= 0.0 {
        return "0".to_owned();
    }
    format!("{number} {name}{}", if per_second { "/s" } else { "" })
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
        assert_eq!(format_rate(120_000, Language::Tr), "120 kB/s");
    }
    #[test]
    fn axis_values_share_the_unit_of_the_largest() {
        let label = |value, top| axis_label(value, top, false, Language::Tr);
        assert_eq!(label(0.0, 1e9), "0");
        assert_eq!(label(2.5e8, 1e9), "0,25 GB");
        assert_eq!(label(1e9, 1e9), "1 GB");
        assert_eq!(label(5e8, 7.5e8), "500 MB");
        assert_eq!(axis_label(5e5, 2e6, true, Language::En), "0.5 MB/s");
        assert_eq!(axis_label(1e5, 1e5, true, Language::En), "100 kB/s");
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
                stop_percent: routelane::usage::quota::DEFAULT_STOP_PERCENT,
                use_anyway: None,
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
        let full = QuotaStatus {
            used_bytes: 21_000_000_000,
            ..q
        };
        assert_eq!(daily_limit(&full, today), 0.0);
    }
}
