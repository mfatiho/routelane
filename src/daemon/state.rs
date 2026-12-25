use crate::backend::{AppliedKernelState, RuntimeStatus};
use crate::domain::Profile;
use crate::health::{Diagnostic, HealthReport};
use crate::ipc::{DaemonStatus, IpcError};

#[derive(Debug, Clone)]
pub struct DaemonState {
    pub desired: Option<Profile>,
    pub applied: Option<AppliedKernelState>,
    pub applied_profile: Option<Profile>,
    pub generation: u64,
    pub event_sequence: u64,
    pub health: HealthReport,
    pub(crate) dns_warning: Option<Diagnostic>,
    pub last_error: Option<IpcError>,
    pub primary: RuntimeStatus,
}

impl DaemonState {
    pub fn new(desired: Option<Profile>) -> Self {
        Self {
            desired,
            applied: None,
            applied_profile: None,
            generation: 0,
            event_sequence: 0,
            health: HealthReport::inactive(),
            dns_warning: None,
            last_error: None,
            primary: RuntimeStatus::default(),
        }
    }

    /// Lists the DNS observation beside the health report. Health itself only
    /// says whether the kernel matches the plan, so its state is unchanged.
    pub(crate) fn with_dns_warning(&self, mut health: HealthReport) -> HealthReport {
        health.diagnostics.extend(self.dns_warning.clone());
        health
    }

    pub fn status(&self) -> DaemonStatus {
        DaemonStatus {
            generation: self.generation,
            event_sequence: self.event_sequence,
            health: self.with_dns_warning(self.health.clone()),
            desired_profile_id: self.desired.as_ref().map(|profile| profile.id.clone()),
            applied_profile_id: self
                .applied
                .as_ref()
                .map(|applied| applied.plan().profile_id.clone()),
            last_error: self.last_error.clone(),
            primary: self.primary.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::HealthState;
    use crate::health::{DiagnosticCode, DiagnosticSubject, Severity};

    /// Health reports whether the kernel matches the plan. A DNS observation
    /// is listed beside it and never turns working routing into a fault.
    #[test]
    fn a_dns_warning_is_listed_without_degrading_health() {
        let mut state = DaemonState::new(None);
        state.dns_warning = Some(Diagnostic::new(
            DiagnosticCode::DnsAnswersChanged,
            "",
            "",
            Severity::Warning,
            DiagnosticSubject::Policy,
            None,
        ));
        for health in [HealthState::Healthy, HealthState::Failed] {
            state.health = HealthReport::from_parts(health, Default::default(), vec![]);
            let reported = state.status().health;
            assert_eq!(reported.state, health);
            assert_eq!(reported.diagnostics.len(), 1);
        }
    }
}
