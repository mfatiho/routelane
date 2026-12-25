use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{DomainError, Lane, LaneId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PrimarySelection {
    #[default]
    FollowSystemDefault,
    Lane(LaneId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingPolicy {
    pub unmatched_traffic: UnmatchedTraffic,
    pub primary: PrimarySelection,
    pub backups: Vec<LaneId>,
    pub automatic_failover: bool,
    /// Lets new public addresses of sites that have a route rule join that
    /// rule without another approval. Omitted while off, so existing policies
    /// keep their exact serialized identity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic_addresses: bool,
    /// Asks for the address of a site that has a route rule only on the
    /// connection of that rule. Omitted while off, like `automatic_addresses`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rule_dns: bool,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            unmatched_traffic: UnmatchedTraffic::PreserveSystem,
            primary: PrimarySelection::FollowSystemDefault,
            backups: Vec::new(),
            automatic_failover: true,
            automatic_addresses: false,
            rule_dns: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UnmatchedTraffic {
    #[default]
    PreserveSystem,
    UsePrimary,
}

impl RoutingPolicy {
    pub(crate) fn validate(&self, lanes: &[Lane]) -> Result<(), DomainError> {
        let exists = |id: &LaneId| lanes.iter().any(|lane| &lane.id == id);
        if let PrimarySelection::Lane(id) = &self.primary {
            if !exists(id) {
                return Err(DomainError::UnknownLane(id.clone()));
            }
        }
        let mut seen = BTreeSet::new();
        for backup in &self.backups {
            if !exists(backup) {
                return Err(DomainError::UnknownLane(backup.clone()));
            }
            if self.primary == PrimarySelection::Lane(backup.clone()) {
                return Err(DomainError::PrimaryIsBackup(backup.clone()));
            }
            if !seen.insert(backup) {
                return Err(DomainError::DuplicateBackupLane(backup.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Journals and grants name a policy by its serialized form.
    #[test]
    fn an_option_that_is_off_leaves_no_trace_in_the_policy() {
        let mut policy = RoutingPolicy::default();
        let json = serde_json::to_string(&policy).unwrap();
        assert!(!json.contains("rule_dns") && !json.contains("automatic_addresses"));
        assert_eq!(
            serde_json::from_str::<RoutingPolicy>(&json).unwrap(),
            policy
        );
        policy.rule_dns = true;
        let json = serde_json::to_string(&policy).unwrap();
        assert!(json.contains("\"rule_dns\":true"));
        assert_eq!(
            serde_json::from_str::<RoutingPolicy>(&json).unwrap(),
            policy
        );
    }
}
