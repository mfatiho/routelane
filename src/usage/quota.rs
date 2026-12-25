use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::calendar::{period_start, LocalDate};
use crate::domain::LaneId;

pub const QUOTA_SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneQuota {
    pub enabled: bool,
    pub limit_bytes: u64,
    pub reset_day: u8,
    pub warn_percent: u8,
    /// Where a connection that may be stopped is stopped. Below 100, because
    /// the operator's own count can differ.
    #[serde(
        default = "default_stop_percent",
        skip_serializing_if = "is_default_stop_percent"
    )]
    pub stop_percent: u8,
    /// First day of the period in which the user chose to go on regardless.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_anyway: Option<LocalDate>,
}

pub const DEFAULT_STOP_PERCENT: u8 = 95;

fn default_stop_percent() -> u8 {
    DEFAULT_STOP_PERCENT
}

fn is_default_stop_percent(percent: &u8) -> bool {
    *percent == DEFAULT_STOP_PERCENT
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuotaError {
    LimitTooSmall,
    InvalidResetDay,
    InvalidWarnPercent,
    InvalidStopPercent,
}

impl std::fmt::Display for QuotaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::LimitTooSmall => "quota limit must be at least 100000000 bytes",
            Self::InvalidResetDay => "reset day must be between 1 and 31",
            Self::InvalidWarnPercent => "warning percent must be between 1 and 99",
            Self::InvalidStopPercent => "stop percent must be between 50 and 100",
        })
    }
}
impl std::error::Error for QuotaError {}

impl LaneQuota {
    pub fn validate(&self) -> Result<(), QuotaError> {
        if self.limit_bytes < 100_000_000 {
            return Err(QuotaError::LimitTooSmall);
        }
        if !(1..=31).contains(&self.reset_day) {
            return Err(QuotaError::InvalidResetDay);
        }
        if !(1..=99).contains(&self.warn_percent) {
            return Err(QuotaError::InvalidWarnPercent);
        }
        if !(50..=100).contains(&self.stop_percent) {
            return Err(QuotaError::InvalidStopPercent);
        }
        Ok(())
    }

    /// Bytes left until the connection has to stop; `None` when it does not
    /// have to in this period.
    pub fn left_before_stop(&self, used: u64, today: LocalDate) -> Option<u64> {
        if !self.enabled || self.use_anyway == Some(period_start(today, self.reset_day)) {
            return None;
        }
        // Whole percents of a large limit still count single bytes.
        let stop = (u128::from(self.limit_bytes) * u128::from(self.stop_percent)).div_ceil(100);
        Some(u64::try_from(stop.saturating_sub(u128::from(used))).unwrap_or(u64::MAX))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuotaSettings {
    pub version: u32,
    pub lanes: BTreeMap<LaneId, LaneQuota>,
}

impl Default for QuotaSettings {
    fn default() -> Self {
        Self {
            version: QUOTA_SETTINGS_VERSION,
            lanes: BTreeMap::new(),
        }
    }
}

impl QuotaSettings {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(error.into()),
        };
        let settings: Self = serde_json::from_slice(&bytes)?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
        self.validate()?;
        super::atomic_save(path.as_ref(), &serde_json::to_vec_pretty(self)?)
    }

    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == QUOTA_SETTINGS_VERSION,
            "unsupported quota settings version {}",
            self.version
        );
        for quota in self.lanes.values() {
            quota.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_validation_rejects_out_of_range_values() {
        let ok = LaneQuota {
            enabled: true,
            limit_bytes: 20_000_000_000,
            reset_day: 1,
            warn_percent: 80,
            stop_percent: DEFAULT_STOP_PERCENT,
            use_anyway: None,
        };
        assert!(ok.validate().is_ok());
        for bad in [
            LaneQuota { reset_day: 0, ..ok },
            LaneQuota {
                reset_day: 32,
                ..ok
            },
            LaneQuota {
                warn_percent: 0,
                ..ok
            },
            LaneQuota {
                warn_percent: 100,
                ..ok
            },
            LaneQuota {
                stop_percent: 49,
                ..ok
            },
            LaneQuota {
                stop_percent: 101,
                ..ok
            },
            LaneQuota {
                limit_bytes: 0,
                ..ok
            },
            LaneQuota {
                limit_bytes: 99_999_999,
                ..ok
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(LaneQuota {
            limit_bytes: 100_000_000,
            reset_day: 31,
            warn_percent: 99,
            ..ok
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn the_stop_point_leaves_a_margin_and_can_be_lifted_for_one_period() {
        let quota = LaneQuota {
            enabled: true,
            limit_bytes: 20_000_000_000,
            reset_day: 1,
            warn_percent: 80,
            stop_percent: 95,
            use_anyway: None,
        };
        let day = |text| LocalDate::parse(text).unwrap();
        let today = day("2026-12-25");
        assert_eq!(
            quota.left_before_stop(14_600_000_000, today),
            Some(4_400_000_000)
        );
        assert_eq!(quota.left_before_stop(18_999_999_999, today), Some(1));
        assert_eq!(quota.left_before_stop(19_000_000_000, today), Some(0));
        assert_eq!(quota.left_before_stop(u64::MAX, today), Some(0));
        let lifted = LaneQuota {
            use_anyway: Some(day("2026-12-01")),
            ..quota.clone()
        };
        assert_eq!(lifted.left_before_stop(u64::MAX, today), None);
        // The next period does not remember it.
        assert_eq!(
            lifted.left_before_stop(19_000_000_000, day("2027-01-01")),
            Some(0)
        );
        let off = LaneQuota {
            enabled: false,
            ..quota.clone()
        };
        assert_eq!(off.left_before_stop(u64::MAX, today), None);
        // Settings that do not use it stay as they were.
        let json = serde_json::to_string(&quota).unwrap();
        assert!(!json.contains("stop_percent") && !json.contains("use_anyway"));
        assert_eq!(serde_json::from_str::<LaneQuota>(&json).unwrap(), quota);
    }
}
