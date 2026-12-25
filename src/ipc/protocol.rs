use std::collections::BTreeSet;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::backend::{DestinationExit, PlanHash, RoutingPreview, RuntimeStatus};
use crate::domain::{LaneId, Profile, ProfileId, RuleId};
use crate::health::HealthReport;
use crate::usage::{
    events::{EventCategory, UsageEvent},
    quota::LaneQuota,
    store::QuotaCrossing,
    UsageReport,
};

/// 2: runtime authority (helper-owned primary/backup decisions).
/// 3: selective routing; status reports the helper's applied routing mode.
/// 4: local usage, quotas and event history (runtime protocol remains 3).
/// 5: activation must reference an approved preview; DNS and rollback evidence.
pub const IPC_PROTOCOL_VERSION: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonEnvelope {
    pub protocol_version: u32,
    pub request_id: String,
    pub request: DaemonRequest,
}

impl DaemonEnvelope {
    pub fn new(request_id: impl Into<String>, request: DaemonRequest) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: request_id.into(),
            request,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "parameters")]
pub enum DaemonRequest {
    GetStatus,
    GetUsage {
        fast_lane: Option<LaneId>,
    },
    SetQuota {
        lane_id: LaneId,
        quota: Option<LaneQuota>,
    },
    CorrectUsage {
        lane_id: LaneId,
        used_bytes: u64,
    },
    ListEvents {
        category: EventCategory,
    },
    ClearEvents,
    /// Returns the daemon's partial desired/applied profile snapshot. Clients
    /// merge these profiles by ID; absence never authorizes local deletion.
    ListProfiles,
    /// Legacy unbound requests are decoded only to return a useful error.
    ApplyProfile(Profile),
    ApplyPreviewed {
        profile: Profile,
        preview: Box<RoutingPreview>,
    },
    /// Read-only: the local-network impact of a draft profile. Saves,
    /// arms and edits nothing.
    PreviewProfile(Profile),
    /// Read-only: which connection new traffic to a site uses right now.
    ExplainDestination {
        host: String,
    },
    SetRuleEnabled {
        profile_id: ProfileId,
        rule_id: RuleId,
        enabled: bool,
    },
    LaunchApplication {
        profile_id: ProfileId,
        rule_id: RuleId,
    },
    AdoptApplicationProcesses {
        profile_id: ProfileId,
        rule_id: RuleId,
    },
    RecoverOrphanedResources,
    Deactivate,
    Subscribe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonResponse {
    pub protocol_version: u32,
    pub request_id: String,
    pub result: Option<DaemonResult>,
    pub error: Option<IpcError>,
}

impl DaemonResponse {
    pub fn success(request_id: impl Into<String>, result: DaemonResult) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: request_id.into(),
            result: Some(result),
            error: None,
        }
    }

    pub fn failure(request_id: impl Into<String>, error: IpcError) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: request_id.into(),
            result: None,
            error: Some(error),
        }
    }
}

// One short-lived message per request; boxing the status would only churn
// every consumer of the wire type.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum DaemonResult {
    Status(DaemonStatus),
    Usage(UsageReport),
    QuotaSaved,
    Events(Vec<UsageEvent>),
    EventsCleared,
    /// Partial profile snapshot for merge/upsert, not an authoritative catalog.
    Profiles(Vec<Profile>),
    Applied(ApplyProfileResult),
    Preview(RoutingPreview),
    Destination(DestinationReport),
    ApplicationLaunched(ApplicationLaunchResult),
    ApplicationProcessesAdopted(ApplicationAdoptionResult),
    OrphanedResourcesRecovered(OrphanRecoveryResult),
    Deactivated,
    Subscribed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub generation: u64,
    pub event_sequence: u64,
    pub health: HealthReport,
    pub desired_profile_id: Option<ProfileId>,
    pub applied_profile_id: Option<ProfileId>,
    pub last_error: Option<IpcError>,
    /// Verified runtime authority from the helper; never derived from config.
    #[serde(default)]
    pub primary: RuntimeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyProfileResult {
    pub generation: u64,
    pub plan_hash: PlanHash,
}

/// How new connections to `host` leave under the applied policy, for every
/// address the system or a connection's own DNS returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationReport {
    pub host: String,
    /// False while routing is off: everything uses the system connection.
    pub active: bool,
    pub addresses: Vec<DestinationAddress>,
    /// What each connection's own DNS answered; a connection that gave no
    /// answer is left out.
    pub dns: Vec<LaneAnswer>,
    /// Connections that send nothing to the internet now, whatever the exits
    /// above say.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub stopped: BTreeSet<LaneId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationAddress {
    pub address: IpAddr,
    pub exit: DestinationExit,
    /// The explicit rule that decided the exit.
    pub rule_id: Option<RuleId>,
    /// Returned by the system resolver now, not only by one connection's DNS.
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneAnswer {
    pub lane_id: LaneId,
    pub interface: String,
    pub addresses: Vec<IpAddr>,
}

impl DestinationReport {
    /// Two connections' DNS servers gave answers with nothing in common. That
    /// can be ordinary load balancing or one of them filtering the name.
    pub fn dns_differs(&self) -> bool {
        let family = |answer: &LaneAnswer, v4: bool| {
            answer
                .addresses
                .iter()
                .copied()
                .filter(|address| address.is_ipv4() == v4)
                .collect::<BTreeSet<_>>()
        };
        [true, false].into_iter().any(|v4| {
            let answers = self
                .dns
                .iter()
                .map(|answer| family(answer, v4))
                .filter(|addresses| !addresses.is_empty())
                .collect::<Vec<_>>();
            answers.iter().enumerate().any(|(index, one)| {
                answers[index + 1..]
                    .iter()
                    .any(|other| one.is_disjoint(other))
            })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationLaunchResult {
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationAdoptionResult {
    pub adopted_count: u32,
    pub skipped_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanRecoveryResult {
    pub cleaned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", content = "value")]
pub enum DaemonEvent {
    QuotaCrossed {
        sequence: u64,
        lane_id: LaneId,
        crossing: QuotaCrossing,
    },
    EventRecorded {
        sequence: u64,
    },
    StateChanged {
        sequence: u64,
        generation: u64,
        health: HealthReport,
    },
    OperationFailed {
        sequence: u64,
        generation: u64,
        health: HealthReport,
        error: IpcError,
    },
    /// The helper changed the effective exit on its own (failover/failback).
    PrimaryChanged {
        sequence: u64,
        generation: u64,
        primary: RuntimeStatus,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcError {
    pub code: String,
    pub message: String,
}

impl IpcError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for IpcError {}

#[cfg(test)]
mod tests {
    use super::{DaemonEnvelope, DaemonRequest, DaemonResult, OrphanRecoveryResult};

    #[test]
    fn orphan_recovery_request_and_result_have_stable_wire_names() {
        let request = DaemonEnvelope::new("recover-1", DaemonRequest::RecoverOrphanedResources);
        let encoded = serde_json::to_value(&request).unwrap();
        assert_eq!(encoded["request"]["method"], "RecoverOrphanedResources");

        let result =
            DaemonResult::OrphanedResourcesRecovered(OrphanRecoveryResult { cleaned: true });
        let encoded = serde_json::to_value(result).unwrap();
        assert_eq!(encoded["kind"], "OrphanedResourcesRecovered");
        assert_eq!(encoded["value"]["cleaned"], true);
    }
}
