//! Best-effort notifications on the user's session bus; no privileged bus calls.
use super::{quota::LaneQuota, store::QuotaCrossing, LocalDate};
use crate::config::Language;
use std::collections::HashMap;

pub trait Notifier: Send + Sync {
    fn notify(&self, summary: &str, body: &str);
}

#[derive(Default)]
pub struct SessionNotifier;
impl Notifier for SessionNotifier {
    fn notify(&self, summary: &str, body: &str) {
        let summary = summary.to_owned();
        let body = body.to_owned();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            log::warn!("session notification unavailable: no async runtime");
            return;
        };
        runtime.spawn(async move {
            if let Err(error) = send(&summary, &body).await {
                log::warn!("session notification unavailable: {error}");
            }
        });
    }
}
/// Many servers read the body as markup, and connection names come from outside
/// (a Wi-Fi network chooses its own name).
fn body_text(body: &str, capabilities: &[String]) -> String {
    if !capabilities.iter().any(|name| name == "body-markup") {
        return body.to_owned();
    }
    body.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn send(summary: &str, body: &str) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;
    let capabilities: Vec<String> = proxy.call("GetCapabilities", &()).await?;
    let body = body_text(body, &capabilities);
    let hints: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    let _: u32 = proxy
        .call(
            "Notify",
            &(
                "RouteLane",
                0u32,
                "network-transmit-receive-symbolic",
                summary,
                body.as_str(),
                Vec::<&str>::new(),
                hints,
                -1i32,
            ),
        )
        .await?;
    Ok(())
}

const MONTHS: [(&str, &str); 12] = [
    ("Ocak", "January"),
    ("Şubat", "February"),
    ("Mart", "March"),
    ("Nisan", "April"),
    ("Mayıs", "May"),
    ("Haziran", "June"),
    ("Temmuz", "July"),
    ("Ağustos", "August"),
    ("Eylül", "September"),
    ("Ekim", "October"),
    ("Kasım", "November"),
    ("Aralık", "December"),
];

/// Possessive suffix of the last spoken word in a Turkish percentage.
pub fn turkish_percent_suffix(percent: u8) -> &'static str {
    match percent % 10 {
        1 | 5 | 8 => "'i",
        2 | 7 => "'si",
        3 | 4 => "'ü",
        6 => "'sı",
        9 => "'u",
        _ => match percent % 100 {
            10 | 30 => "'u",
            20 | 50 => "'si",
            40 | 60 | 90 => "'ı",
            70 | 80 => "'i",
            // Zero (sıfır) and whole hundreds (yüz).
            _ if percent == 0 => "'ı",
            _ => "'ü",
        },
    }
}

pub fn quota_notification(
    lane: &str,
    crossing: &QuotaCrossing,
    settings: &LaneQuota,
    reset: LocalDate,
    language: Language,
) -> String {
    match (language, crossing) {
        (Language::Tr, QuotaCrossing::Full { .. }) => {
            format!("{lane} kotası doldu — operatörünüz ek ücret alabilir.")
        }
        (Language::En, QuotaCrossing::Full { .. }) => {
            format!("{lane} quota is full — your operator may charge extra.")
        }
        (_, QuotaCrossing::Warning { used, limit }) => {
            let left = gb(limit.saturating_sub(*used), language, true);
            let used = gb(*used, language, false);
            let limit = gb(*limit, language, true);
            let percent = settings.warn_percent;
            let date = reset_date(reset, language);
            match language {
                Language::Tr => {
                    let percent_suffix = turkish_percent_suffix(percent);
                    format!("{lane} kotasının %{percent}{percent_suffix} doldu — {used} / {limit} GB · {left} GB kaldı · {date} yenilenir")
                }
                Language::En => format!("{lane} quota is {percent}% used — {used} / {limit} GB · {left} GB left · renews on {date}"),
            }
        }
    }
}
/// `stopped`: the connection was closed; otherwise it is open again.
pub fn quota_stop_notification(
    lane: &str,
    stopped: bool,
    reset: LocalDate,
    language: Language,
) -> String {
    let date = reset_date(reset, language);
    match (language, stopped) {
        (Language::Tr, true) => format!(
            "{lane} durduruldu — kotası dolmak üzere. Üzerinden internete trafik çıkmıyor · {date} yenilenir"
        ),
        (Language::En, true) => format!(
            "{lane} was stopped — its quota is almost used up. It sends nothing to the internet · renews on {date}"
        ),
        (Language::Tr, false) => format!("{lane} yeniden açıldı."),
        (Language::En, false) => format!("{lane} is open again."),
    }
}

/// "1 Aralık'ta" or "1 December".
fn reset_date(reset: LocalDate, language: Language) -> String {
    let month = MONTHS
        .get(usize::from(reset.month).saturating_sub(1))
        .map_or("", |(tr, en)| match language {
            Language::Tr => tr,
            Language::En => en,
        });
    match language {
        Language::Tr => {
            let suffix = match reset.month {
                1 | 2 | 3 | 5 | 8 | 12 => "ta",
                9 | 10 => "de",
                _ => "da",
            };
            format!("{} {month}'{suffix}", reset.day)
        }
        Language::En => format!("{} {month}", reset.day),
    }
}

fn gb(bytes: u64, language: Language, trim: bool) -> String {
    let mut value = format!("{:.1}", bytes as f64 / 1_000_000_000.0);
    if trim && value.ends_with(".0") {
        value.truncate(value.len() - 2);
    }
    if language == Language::Tr {
        value = value.replace('.', ",");
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_connection_name_cannot_add_markup_to_a_notification() {
        let name = "<a href=\"https://site.example\">Wi-Fi</a> & co";
        let markup = ["actions".to_owned(), "body-markup".to_owned()];
        assert_eq!(
            body_text(name, &markup),
            "&lt;a href=\"https://site.example\"&gt;Wi-Fi&lt;/a&gt; &amp; co"
        );
        // A plain-text server shows the text as it is.
        assert_eq!(body_text(name, &markup[..1]), name);
    }
    #[test]
    fn turkish_percent_suffix_follows_the_spoken_number() {
        for (n, suffix) in [
            (80, "'i"),
            (90, "'ı"),
            (50, "'si"),
            (75, "'i"),
            (66, "'sı"),
            (40, "'ı"),
            (10, "'u"),
            (99, "'u"),
            (23, "'ü"),
            (1, "'i"),
            (2, "'si"),
            (4, "'ü"),
            (7, "'si"),
            (8, "'i"),
            (20, "'si"),
            (30, "'u"),
            (60, "'ı"),
            (70, "'i"),
        ] {
            assert_eq!(turkish_percent_suffix(n), suffix, "{n}");
        }
        let settings = LaneQuota {
            enabled: true,
            limit_bytes: 20_000_000_000,
            reset_day: 1,
            warn_percent: 90,
            stop_percent: crate::usage::quota::DEFAULT_STOP_PERCENT,
            use_anyway: None,
        };
        let warning = QuotaCrossing::Warning {
            used: 18_000_000_000,
            limit: settings.limit_bytes,
        };
        assert!(quota_notification(
            "VINN",
            &warning,
            &settings,
            LocalDate::parse("2026-12-01").unwrap(),
            Language::Tr
        )
        .starts_with("VINN kotasının %90'ı doldu — "));
    }
    #[test]
    fn quota_notifications_match_both_languages() {
        let settings = LaneQuota {
            enabled: true,
            limit_bytes: 20_000_000_000,
            reset_day: 1,
            warn_percent: 80,
            stop_percent: crate::usage::quota::DEFAULT_STOP_PERCENT,
            use_anyway: None,
        };
        let reset = LocalDate::parse("2026-12-01").unwrap();
        let warning = QuotaCrossing::Warning {
            used: 16_000_000_000,
            limit: settings.limit_bytes,
        };
        let full = QuotaCrossing::Full {
            used: settings.limit_bytes,
            limit: settings.limit_bytes,
        };
        assert_eq!(
            quota_notification("VINN", &warning, &settings, reset, Language::Tr),
            "VINN kotasının %80'i doldu — 16,0 / 20 GB · 4 GB kaldı · 1 Aralık'ta yenilenir"
        );
        assert_eq!(
            quota_notification("VINN", &full, &settings, reset, Language::Tr),
            "VINN kotası doldu — operatörünüz ek ücret alabilir."
        );
        assert_eq!(
            quota_notification("VINN", &warning, &settings, reset, Language::En),
            "VINN quota is 80% used — 16.0 / 20 GB · 4 GB left · renews on 1 December"
        );
        assert_eq!(
            quota_notification("VINN", &full, &settings, reset, Language::En),
            "VINN quota is full — your operator may charge extra."
        );
    }
}
