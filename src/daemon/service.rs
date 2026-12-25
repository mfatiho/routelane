use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use tokio::process::Command;
use tokio::sync::{broadcast, Mutex};

use crate::application::{is_sandbox_launcher, matching_processes, RunningProcess};
use crate::backend::{
    check_application_blocks, destination_exit, is_public_address, policy_hash, routing_preview,
    rule_connection, AddressExtension, AddressExtensionResponse, AppliedKernelState, ApplyResponse,
    CleanupResponse, DestinationExit, InspectResponse, KernelPlan, OrphanRecoveryResponse,
    PlanError, PlanHash, PrimarySelector, ResolutionSnapshot, RestoreResponse, RoutingPreview,
    RuntimeActivation, RuntimeApplyResponse, RuntimePhase, RuntimeStatus, StopRequest,
    TopologySnapshot, RUNTIME_PROTOCOL_VERSION,
};
use crate::dns::{
    links,
    periodic::resolve_domain,
    resolved::{answer_through, interface_answers},
};
use crate::domain::{
    normalize_lane_names, parse_host, validate_profile, HealthState, Lane, LaneId, Profile,
    ProfileId, RuleId, RuleSource, RuleTarget,
};
use crate::health::{
    evaluate_health, kernel_resources_match_plan, Diagnostic, DiagnosticCode, DiagnosticSubject,
    HealthReport, Severity, SuggestedAction,
};
use crate::ipc::{
    ApplicationAdoptionResult, ApplicationLaunchResult, ApplyProfileResult, DaemonEnvelope,
    DaemonEvent, DaemonRequest, DaemonResponse, DaemonResult, DestinationAddress,
    DestinationReport, IpcError, LaneAnswer, OrphanRecoveryResult, IPC_PROTOCOL_VERSION,
};

use super::observed::ObservedAnswers;
use super::DaemonState;
use crate::config::Language;
use crate::usage::{
    events::EventKind,
    notify::{quota_notification, quota_stop_notification, Notifier, SessionNotifier},
    UsageService,
};

const EVENT_CAPACITY: usize = 32;
const PREVIEW_LIFETIME: std::time::Duration = std::time::Duration::from_secs(120);

struct PreviewSnapshot {
    issued: tokio::time::Instant,
    preview: RoutingPreview,
    resolutions: ResolutionSnapshot,
}
const MAX_CONFIG_BYTES: u64 = 1_048_576;
const HELPER_BUS_NAME: &str = "io.github.routelane.Helper";
const HELPER_OBJECT_PATH: &str = "/io/github/routelane/Helper";
const HELPER_INTERFACE: &str = "io.github.routelane.Helper1";
const HELPER2_INTERFACE: &str = "io.github.routelane.Helper2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonError {
    code: String,
    message: String,
}

impl DaemonError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn helper(message: impl Into<String>) -> Self {
        Self::new("DAEMON_HELPER_FAILED", message)
    }

    pub fn protocol_mismatch() -> Self {
        Self::new(
            "DAEMON_HELPER_PROTOCOL_MISMATCH",
            format!("the installed routelane-helper does not provide runtime protocol {RUNTIME_PROTOCOL_VERSION}; install matching RouteLane daemon and helper versions"),
        )
    }

    pub fn authorization(message: impl Into<String>) -> Self {
        Self::new("DAEMON_NEEDS_AUTHORIZATION", message)
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self::new("DAEMON_PROFILE_INVALID", message)
    }

    fn topology(message: impl Into<String>) -> Self {
        Self::new("DAEMON_TOPOLOGY_FAILED", message)
    }

    fn resolution(message: impl Into<String>) -> Self {
        Self::new("DAEMON_RESOLUTION_FAILED", message)
    }

    fn config(message: impl Into<String>) -> Self {
        Self::new("DAEMON_CONFIG_FAILED", message)
    }
}

impl std::fmt::Display for DaemonError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DaemonError {}

impl From<DaemonError> for IpcError {
    fn from(error: DaemonError) -> Self {
        Self::new(error.code, error.message)
    }
}

#[async_trait]
pub trait TopologyProvider: Send + Sync {
    async fn snapshot(&self, profile: &Profile) -> Result<TopologySnapshot, DaemonError>;
}

#[async_trait]
pub trait ResolutionProvider: Send + Sync {
    async fn snapshot(&self, profile: &Profile) -> Result<ResolutionSnapshot, DaemonError>;
    /// `snapshot`, but asks the interface given for a rule and nobody else.
    async fn snapshot_through(
        &self,
        profile: &Profile,
        _connections: &BTreeMap<RuleId, String>,
    ) -> Result<ResolutionSnapshot, DaemonError> {
        self.snapshot(profile).await
    }
    /// What a program on this computer is told for `host` right now.
    async fn host_answers(&self, _host: &str) -> Result<Vec<IpAddr>, DaemonError> {
        Err(DaemonError::resolution("host lookups are unavailable"))
    }
    /// What the DNS servers of each interface answer, in order; empty when an
    /// interface has none or gave no answer.
    async fn interface_answers(&self, _host: &str, interfaces: &[String]) -> Vec<Vec<IpAddr>> {
        vec![vec![]; interfaces.len()]
    }
}

#[async_trait]
pub trait PrivilegedHelperClient: Send + Sync {
    /// The helper's runtime protocol (read-only Helper2 query). A peer that
    /// cannot answer is incompatible; there is no assumed default.
    async fn runtime_protocol_version(&self) -> Result<u32, DaemonError> {
        Err(DaemonError::protocol_mismatch())
    }
    async fn apply(&self, plan: &KernelPlan) -> Result<ApplyResponse, DaemonError>;
    async fn restore(
        &self,
        failed_candidate: &KernelPlan,
        previous: Option<&KernelPlan>,
    ) -> Result<RestoreResponse, DaemonError>;
    async fn inspect(&self) -> Result<InspectResponse, DaemonError>;
    async fn cleanup(&self) -> Result<CleanupResponse, DaemonError>;
    async fn recover_orphaned_resources(&self) -> Result<OrphanRecoveryResponse, DaemonError>;
    async fn prepare_application_cgroup(&self, _rule_id: &RuleId) -> Result<PathBuf, DaemonError> {
        Err(DaemonError::helper(
            "application cgroup operations are unavailable",
        ))
    }
    async fn adopt_application_process(
        &self,
        _rule_id: &RuleId,
        _process: &RunningProcess,
    ) -> Result<(), DaemonError> {
        Err(DaemonError::helper(
            "application cgroup operations are unavailable",
        ))
    }
    /// Arms helper-owned runtime authority (Helper2). A helper without it is
    /// an older, incompatible peer.
    async fn activate_runtime(
        &self,
        _activation: &RuntimeActivation,
    ) -> Result<RuntimeApplyResponse, DaemonError> {
        Err(DaemonError::protocol_mismatch())
    }
    /// In-process helpers may share their activation implementation. The
    /// system client requires the preview-aware method; it never downgrades.
    async fn activate_previewed(
        &self,
        activation: &RuntimeActivation,
        _preview: &RoutingPreview,
    ) -> Result<RuntimeApplyResponse, DaemonError> {
        self.activate_runtime(activation).await
    }
    /// Adds resolved addresses to the armed policy, if it allows that. Asks
    /// for no authorization.
    async fn extend_addresses(
        &self,
        _extension: &AddressExtension,
    ) -> Result<AddressExtensionResponse, DaemonError> {
        Err(DaemonError::protocol_mismatch())
    }
    /// Stops connections that the armed policy allows to stop, or opens them.
    /// Asks for no authorization.
    async fn set_stopped_connections(
        &self,
        _request: &StopRequest,
    ) -> Result<RuntimeStatus, DaemonError> {
        Err(DaemonError::protocol_mismatch())
    }
    async fn restore_runtime(&self, _receipt: &str) -> Result<RuntimeStatus, DaemonError> {
        Err(DaemonError::protocol_mismatch())
    }
}

pub trait ConfigRepository: Send + Sync {
    fn saved_lanes(&self) -> Vec<Lane> {
        vec![]
    }
    fn language(&self) -> Language {
        Language::default()
    }
    fn load(&self) -> Result<Option<Profile>, DaemonError>;
    fn save(&self, desired: Option<&Profile>) -> Result<(), DaemonError>;
}

pub struct DaemonService<T, R, H, C>
where
    T: TopologyProvider,
    R: ResolutionProvider,
    H: PrivilegedHelperClient,
    C: ConfigRepository,
{
    state: Mutex<DaemonState>,
    mutation: Mutex<()>,
    previews: Mutex<std::collections::VecDeque<PreviewSnapshot>>,
    reconciliation: Mutex<ReconciliationGate>,
    reconciliation_attempts: AtomicU64,
    topology: T,
    resolutions: R,
    observed: Mutex<ObservedAnswers>,
    helper: H,
    config: C,
    events: broadcast::Sender<DaemonEvent>,
    usage: Option<Arc<UsageService>>,
    notifier: Arc<dyn Notifier>,
    /// Why the last change of the stopped connections failed.
    stop_failure: Mutex<Option<String>>,
}

impl<T, R, H, C> DaemonService<T, R, H, C>
where
    T: TopologyProvider,
    R: ResolutionProvider,
    H: PrivilegedHelperClient,
    C: ConfigRepository,
{
    pub fn new(topology: T, resolutions: R, helper: H, config: C) -> Result<Self, DaemonError> {
        let desired = config.load()?;
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        Ok(Self {
            state: Mutex::new(DaemonState::new(desired)),
            mutation: Mutex::new(()),
            previews: Mutex::new(Default::default()),
            reconciliation: Mutex::new(ReconciliationGate::default()),
            reconciliation_attempts: AtomicU64::new(0),
            topology,
            resolutions,
            observed: Mutex::default(),
            helper,
            config,
            events,
            usage: None,
            notifier: Arc::new(SessionNotifier),
            stop_failure: Mutex::default(),
        })
    }

    pub fn with_usage(mut self, usage: Arc<UsageService>) -> Self {
        self.usage = Some(usage);
        self
    }

    pub fn with_notifier(mut self, notifier: Arc<dyn Notifier>) -> Self {
        self.notifier = notifier;
        self
    }

    pub fn subscriber_count(&self) -> usize {
        self.events.receiver_count()
    }

    fn usage(&self) -> Result<&UsageService, DaemonError> {
        self.usage.as_deref().ok_or_else(|| {
            DaemonError::new(
                "DAEMON_USAGE_UNAVAILABLE",
                "local usage service is unavailable",
            )
        })
    }

    async fn usage_request(&self, request: DaemonRequest) -> Result<DaemonResult, DaemonError> {
        let usage = self.usage()?;
        match request {
            DaemonRequest::GetUsage { fast_lane } => {
                let lanes = self.usage_lanes().await;
                Ok(DaemonResult::Usage(usage.report(&lanes, fast_lane)))
            }
            DaemonRequest::SetQuota { lane_id, quota } => {
                self.require_usage_lane(&lane_id).await?;
                usage.set_quota(&lane_id, quota)?;
                usage.request_sample();
                Ok(DaemonResult::QuotaSaved)
            }
            DaemonRequest::CorrectUsage {
                lane_id,
                used_bytes,
            } => {
                self.require_usage_lane(&lane_id).await?;
                let crossings = usage.correct(&lane_id, used_bytes)?;
                self.quota_crossings(crossings).await;
                usage.request_sample();
                Ok(DaemonResult::QuotaSaved)
            }
            DaemonRequest::ListEvents { category } => {
                Ok(DaemonResult::Events(usage.events(category)))
            }
            DaemonRequest::ClearEvents => {
                usage.clear_events()?;
                Ok(DaemonResult::EventsCleared)
            }
            _ => unreachable!("only usage requests are dispatched here"),
        }
    }

    /// Desired lanes take precedence over other saved profiles with the same lane id.
    pub async fn usage_lanes(&self) -> Vec<Lane> {
        let mut lanes = self
            .state
            .lock()
            .await
            .desired
            .as_ref()
            .map(|profile| profile.lanes.clone())
            .unwrap_or_default();
        for lane in self.config.saved_lanes() {
            if !lanes.iter().any(|existing| existing.id == lane.id) {
                lanes.push(lane);
            }
        }
        lanes
    }

    async fn require_usage_lane(&self, id: &crate::domain::LaneId) -> Result<(), DaemonError> {
        if self.usage_lanes().await.iter().any(|lane| &lane.id == id) {
            Ok(())
        } else {
            Err(DaemonError::validation(
                "lane is not in a desired or saved profile",
            ))
        }
    }

    /// Samples desired and saved lanes without reconciling or taking the routing mutation lock.
    pub async fn sample_usage(&self) {
        if let Some(usage) = &self.usage {
            let lanes = self.usage_lanes().await;
            self.quota_crossings(usage.tick(&lanes)).await;
            self.follow_quota_stops(usage).await;
        }
    }

    /// Stops the connections whose quota is used up, and opens them again,
    /// where the armed policy allows that. A failure is tried again at the
    /// next sample, which then comes soon.
    async fn follow_quota_stops(&self, usage: &UsageService) {
        let Some((allowed, stopped)) = self.stoppable_connections().await else {
            usage.watch_stops(BTreeSet::new(), false);
            return;
        };
        let wanted = usage.exhausted(&allowed);
        if wanted != stopped {
            self.change_stopped_connections(usage, &wanted).await;
        }
        let stopped = match self.stoppable_connections().await {
            Some((_, stopped)) => stopped,
            None => stopped,
        };
        usage.watch_stops(&allowed - &stopped, wanted != stopped);
    }

    /// The connections that the armed policy allows to stop, and those that
    /// are stopped.
    async fn stoppable_connections(&self) -> Option<(BTreeSet<LaneId>, BTreeSet<LaneId>)> {
        let state = self.state.lock().await;
        let allowed = &state.applied_profile.as_ref()?.routing.quota_stop;
        (!allowed.is_empty() && state.primary.phase == RuntimePhase::Armed)
            .then(|| (allowed.clone(), state.primary.stopped.clone()))
    }

    async fn change_stopped_connections(&self, usage: &UsageService, wanted: &BTreeSet<LaneId>) {
        let _mutation = self.mutation.lock().await;
        // Another operation may have finished while this one waited.
        let Some((allowed, before)) = self.stoppable_connections().await else {
            return;
        };
        if !wanted.is_subset(&allowed) || *wanted == before {
            return;
        }
        let request = StopRequest {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            expected_generation: self.state.lock().await.generation,
            stopped: wanted.clone(),
        };
        let result = self.helper.set_stopped_connections(&request).await;
        let failure = result.as_ref().err().map(ToString::to_string);
        {
            // Tried every two seconds: say each reason once.
            let mut last = self.stop_failure.lock().await;
            if let Some(failure) = failure.as_ref().filter(|_| *last != failure) {
                eprintln!("routelane daemon could not change the stopped connections: {failure}");
            }
            *last = failure;
        }
        if result.is_err() {
            return;
        }
        self.follow_runtime_locked(None).await;
        let lanes = self.usage_lanes().await;
        for lane in lanes {
            let stopped = wanted.contains(&lane.id);
            if stopped == before.contains(&lane.id) {
                continue;
            }
            let lane_id = lane.id.clone();
            self.record_usage(if stopped {
                EventKind::QuotaStopped { lane_id }
            } else {
                EventKind::QuotaReopened { lane_id }
            })
            .await;
            // Also with an open window: a dead connection needs its reason.
            let reset = usage.next_reset(&lane.id);
            self.notifier.notify(
                "RouteLane",
                &quota_stop_notification(&lane.name, stopped, reset, self.config.language()),
            );
        }
    }

    async fn quota_crossings(
        &self,
        crossings: Vec<(crate::domain::LaneId, crate::usage::store::QuotaCrossing)>,
    ) {
        let Some(usage) = &self.usage else { return };
        for (lane_id, crossing) in crossings {
            use crate::usage::store::QuotaCrossing;
            let kind = match crossing {
                QuotaCrossing::Warning { used, limit } => EventKind::QuotaWarning {
                    lane_id: lane_id.clone(),
                    used,
                    limit,
                },
                QuotaCrossing::Full { used, limit } => EventKind::QuotaFull {
                    lane_id: lane_id.clone(),
                    used,
                    limit,
                },
            };
            if let Err(error) = usage.record(kind) {
                log::warn!("record quota crossing: {error}");
            }
            // The subscriber decision and event publication happen together, without yielding.
            let mut state = self.state.lock().await;
            if self.subscriber_count() > 0 {
                let sequence = advance_event_sequence(&mut state);
                if self
                    .events
                    .send(DaemonEvent::QuotaCrossed {
                        sequence,
                        lane_id: lane_id.clone(),
                        crossing: crossing.clone(),
                    })
                    .is_ok()
                {
                    continue;
                }
            }
            drop(state);
            let lane = self
                .usage_lanes()
                .await
                .into_iter()
                .find(|lane| lane.id == lane_id);
            if let Some(lane) = lane {
                if let Some(quota) = usage
                    .report(std::slice::from_ref(&lane), None)
                    .lanes
                    .into_iter()
                    .next()
                    .and_then(|lane| lane.quota)
                {
                    let text = quota_notification(
                        &lane.name,
                        &crossing,
                        &quota.settings,
                        quota.next_reset,
                        self.config.language(),
                    );
                    self.notifier.notify("RouteLane", &text);
                }
            }
        }
    }

    async fn record_usage(&self, kind: EventKind) {
        if let Some(usage) = &self.usage {
            if let Err(error) = usage.record(kind) {
                log::warn!("record daemon event: {error}");
                return;
            }
            let mut state = self.state.lock().await;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::EventRecorded { sequence });
        }
    }

    pub async fn state(&self) -> DaemonState {
        self.state.lock().await.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DaemonEvent> {
        self.events.subscribe()
    }

    pub async fn handle(&self, envelope: DaemonEnvelope) -> DaemonResponse {
        let request_id = envelope.request_id.clone();
        if envelope.protocol_version != IPC_PROTOCOL_VERSION {
            return DaemonResponse::failure(
                request_id,
                IpcError::new(
                    "IPC_UNSUPPORTED_PROTOCOL_VERSION",
                    format!(
                        "protocol version {} is unsupported; expected {IPC_PROTOCOL_VERSION}; install matching RouteLane GUI, CLI and daemon versions",
                        envelope.protocol_version
                    ),
                ),
            );
        }
        if envelope.request_id.is_empty() {
            return DaemonResponse::failure(
                request_id,
                IpcError::new("IPC_INVALID_REQUEST_ID", "request_id must not be empty"),
            );
        }

        let result = match envelope.request {
            request @ (DaemonRequest::GetUsage { .. }
            | DaemonRequest::SetQuota { .. }
            | DaemonRequest::CorrectUsage { .. }
            | DaemonRequest::ListEvents { .. }
            | DaemonRequest::ClearEvents) => self.usage_request(request).await,
            DaemonRequest::GetStatus => Ok(DaemonResult::Status(self.current_status().await)),
            DaemonRequest::ListProfiles => {
                let _ = self.ensure_reconciled().await;
                let partial_profiles = self
                    .state
                    .lock()
                    .await
                    .desired
                    .clone()
                    .into_iter()
                    .collect();
                Ok(DaemonResult::Profiles(partial_profiles))
            }
            DaemonRequest::ApplyProfile(_) | DaemonRequest::SetRuleEnabled { .. } => {
                Err(DaemonError::new(
                    "DAEMON_PREVIEW_REQUIRED",
                    "preview this profile with a matching RouteLane client before applying",
                ))
            }
            DaemonRequest::ApplyPreviewed { profile, preview } => self
                .apply_previewed(profile, *preview)
                .await
                .map(DaemonResult::Applied),
            DaemonRequest::PreviewProfile(profile) => self
                .preview_profile(profile)
                .await
                .map(DaemonResult::Preview),
            DaemonRequest::ExplainDestination { host } => self
                .explain_destination(&host)
                .await
                .map(DaemonResult::Destination),
            DaemonRequest::LaunchApplication {
                profile_id,
                rule_id,
            } => self
                .launch_application(profile_id, rule_id)
                .await
                .map(DaemonResult::ApplicationLaunched),
            DaemonRequest::AdoptApplicationProcesses {
                profile_id,
                rule_id,
            } => self
                .adopt_application_processes(profile_id, rule_id)
                .await
                .map(DaemonResult::ApplicationProcessesAdopted),
            DaemonRequest::RecoverOrphanedResources => self
                .recover_orphaned_resources()
                .await
                .map(DaemonResult::OrphanedResourcesRecovered),
            DaemonRequest::Deactivate => {
                self.deactivate().await.map(|()| DaemonResult::Deactivated)
            }
            DaemonRequest::Subscribe => Ok(DaemonResult::Subscribed),
        };

        match result {
            Ok(result) => DaemonResponse::success(request_id, result),
            Err(error) => DaemonResponse::failure(request_id, error.into()),
        }
    }

    pub async fn launch_application(
        &self,
        profile_id: ProfileId,
        rule_id: RuleId,
    ) -> Result<ApplicationLaunchResult, DaemonError> {
        let _mutation = self.mutation.lock().await;
        self.ensure_reconciled().await.result?;
        let selector = self.application_selector(&profile_id, &rule_id).await?;
        let program = selector
            .launch
            .as_ref()
            .map_or(selector.executable_path.as_path(), |launch| {
                launch.executable.as_path()
            });
        let cgroup = self.helper.prepare_application_cgroup(&rule_id).await?;
        let control = cgroup.join("cgroup.procs");
        let mut command = Command::new(program);
        if let Some(launch) = &selector.launch {
            command.args(&launch.arguments);
        }
        unsafe {
            command.pre_exec(move || {
                let mut file = OpenOptions::new().write(true).open(&control)?;
                writeln!(file, "{}", libc::getpid())?;
                Ok(())
            });
        }
        let mut child = command
            .spawn()
            .map_err(|error| DaemonError::helper(format!("start application: {error}")))?;
        let pid = child
            .id()
            .ok_or_else(|| DaemonError::helper("started application has no PID"))?;
        tokio::spawn(async move {
            if let Err(error) = child.wait().await {
                log::warn!("wait for launched application {pid}: {error}");
            }
        });
        Ok(ApplicationLaunchResult { pid })
    }

    pub async fn adopt_application_processes(
        &self,
        profile_id: ProfileId,
        rule_id: RuleId,
    ) -> Result<ApplicationAdoptionResult, DaemonError> {
        let _mutation = self.mutation.lock().await;
        self.ensure_reconciled().await.result?;
        let selector = self.application_selector(&profile_id, &rule_id).await?;
        let processes = matching_processes(&selector);
        let mut adopted_count = 0;
        let mut skipped_count = 0;
        for process in processes {
            match self
                .helper
                .adopt_application_process(&rule_id, &process)
                .await
            {
                Ok(()) => adopted_count += 1,
                Err(error) if error.code() == "DAEMON_NEEDS_AUTHORIZATION" => return Err(error),
                Err(_) => skipped_count += 1,
            }
        }
        Ok(ApplicationAdoptionResult {
            adopted_count,
            skipped_count,
        })
    }

    async fn application_selector(
        &self,
        profile_id: &ProfileId,
        rule_id: &RuleId,
    ) -> Result<crate::domain::ApplicationSelector, DaemonError> {
        let state = self.state.lock().await;
        if state
            .applied
            .as_ref()
            .is_none_or(|applied| &applied.plan().profile_id != profile_id)
        {
            return Err(DaemonError::new("DAEMON_APPLICATION_INACTIVE", "Enable the application's routing profile before launching or adopting its processes."));
        }
        let profile = state
            .applied_profile
            .as_ref()
            .filter(|profile| &profile.id == profile_id)
            .ok_or_else(|| DaemonError::validation("application profile is unavailable"))?;
        let rule = profile
            .rules
            .iter()
            .find(|rule| &rule.id == rule_id && rule.enabled)
            .ok_or_else(|| DaemonError::validation("application rule is unavailable"))?;
        let selector = match &rule.source {
            RuleSource::Application(selector) => selector.clone(),
            RuleSource::Any => {
                return Err(DaemonError::validation("rule is not an application rule"));
            }
        };
        drop(state);
        // Both launch and adoption must reject shared sandbox launchers. Matching
        // /usr/bin/snap or flatpak could otherwise select unrelated applications.
        for program in std::iter::once(&selector.executable_path)
            .chain(selector.launch.as_ref().map(|launch| &launch.executable))
        {
            fs::canonicalize(program).map_err(|error| {
                DaemonError::validation(format!("application executable is unavailable: {error}"))
            })?;
            if is_sandbox_launcher(program) {
                return Err(DaemonError::new(
                    "DAEMON_APPLICATION_SANDBOX_UNSUPPORTED",
                    "Snap/Flatpak application routing is not supported. Select an application installed directly on the host.",
                ));
            }
        }
        Ok(selector)
    }

    /// Read-only local-network impact of `profile` from the helper's fresh
    /// root observation. Saves, arms, prepares and records nothing; without
    /// observed facts it fails instead of returning a clean preview.
    pub async fn preview_profile(&self, profile: Profile) -> Result<RoutingPreview, DaemonError> {
        validate_profile(&profile)
            .map_err(|error| DaemonError::validation(format!("{error:?}")))?;
        self.require_helper_protocol().await?;
        let answers = self.resolve_sites(&profile).await?;
        let resolutions = self.with_observed_answers(&profile, answers).await;
        // Refuse here what the helper would refuse after authorization.
        if let Err(PlanError::ApplicationBlockConflict { steering, block }) =
            check_application_blocks(&profile, &resolutions)
        {
            return Err(DaemonError::new(
                "DAEMON_APPLICATION_BLOCK_CONFLICT",
                format!(
                    "block rule '{}' partially overlaps the earlier rule '{}' and application rules make their order ambiguous; move the block first or split the networks",
                    block.as_str(),
                    steering.as_str()
                ),
            ));
        }
        let preview = self.observe_preview(&profile, &resolutions).await?;
        let mut previews = self.previews.lock().await;
        if previews.len() >= 8 {
            previews.pop_front();
        }
        previews.push_back(PreviewSnapshot {
            issued: tokio::time::Instant::now(),
            preview: preview.clone(),
            resolutions,
        });
        Ok(preview)
    }

    /// The addresses of every site rule. A profile with `rule_dns` has each
    /// site asked only on the connection of its rule while that is up.
    async fn resolve_sites(&self, profile: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
        if !profile.routing.rule_dns {
            return self.resolutions.snapshot(profile).await;
        }
        let topology = self.topology.snapshot(profile).await?;
        let decision = PrimarySelector::new(profile, &topology).update(
            &profile.routing,
            &topology,
            std::time::Duration::ZERO,
        );
        let sites = profile
            .site_rules()
            .into_iter()
            .filter_map(|(name, rule)| {
                let id = rule_connection(&rule.action, &decision)?;
                let lane = profile.lanes.iter().find(|lane| lane.id == id)?;
                let interface = lane.interface.as_str();
                topology
                    .interface(interface)
                    .is_some_and(|entry| entry.link_ready)
                    .then(|| (name, interface.to_owned()))
            })
            .collect::<BTreeMap<_, _>>();
        // Also a later or application rule for the same name.
        let connections = profile
            .rules
            .iter()
            .filter_map(|rule| {
                let RuleTarget::Domain(name) = rule.target.normalized() else {
                    return None;
                };
                Some((rule.id.clone(), sites.get(&name)?.clone()))
            })
            .collect();
        self.resolutions
            .snapshot_through(profile, &connections)
            .await
    }

    /// Which connection new traffic to `host` uses under the applied policy.
    /// Reads and resolves only.
    pub async fn explain_destination(&self, host: &str) -> Result<DestinationReport, DaemonError> {
        let host = parse_host(host)
            .ok_or_else(|| DaemonError::validation("enter a site name, address or URL"))?;
        let _ = self.ensure_reconciled().await;
        let (plan, lanes) = {
            let state = self.state.lock().await;
            let plan = state.applied.as_ref().map(|applied| applied.plan().clone());
            if state.applied_profile.is_none()
                && plan.as_ref().is_some_and(|plan| plan.rules.is_empty())
                && belongs_to_another_user(&state.primary, effective_uid())
            {
                return Err(DaemonError::new(
                    "DAEMON_OTHER_USER_ACTIVE",
                    "another user enabled routing; its rules are visible only to that user",
                ));
            }
            let lanes = match (&plan, &state.desired) {
                (Some(plan), _) => plan
                    .lanes
                    .iter()
                    .map(|lane| (lane.id.clone(), lane.interface.clone()))
                    .collect(),
                (None, Some(profile)) => profile
                    .lanes
                    .iter()
                    .map(|lane| (lane.id.clone(), lane.interface.as_str().to_owned()))
                    .collect(),
                (None, None) => vec![],
            };
            // Asking every connection would tell the others what this one
            // keeps to itself.
            let only = state
                .applied_profile
                .as_ref()
                .filter(|_| plan.is_some())
                .and_then(|profile| own_connection(profile, &state.primary, &host));
            let lanes: Vec<(LaneId, String)> = lanes;
            let lanes = match only {
                Some(id) => lanes.into_iter().filter(|(lane, _)| *lane == id).collect(),
                None => lanes,
            };
            (plan, lanes)
        };
        let (current, dns) = if let Ok(address) = host.parse::<IpAddr>() {
            (vec![address], vec![])
        } else {
            let interfaces = lanes
                .iter()
                .map(|(_, interface)| interface.clone())
                .collect::<Vec<_>>();
            let (current, answers) = tokio::join!(
                self.resolutions.host_answers(&host),
                self.resolutions.interface_answers(&host, &interfaces)
            );
            let dns = lanes
                .into_iter()
                .zip(answers)
                .filter(|(_, addresses)| !addresses.is_empty())
                .map(|((lane_id, interface), mut addresses)| {
                    addresses.sort_unstable();
                    addresses.dedup();
                    LaneAnswer {
                        lane_id,
                        interface,
                        addresses,
                    }
                })
                .collect::<Vec<_>>();
            match current {
                Ok(current) => (current, dns),
                // One connection's DNS may still know the name.
                Err(_) if !dns.is_empty() => (vec![], dns),
                Err(error) => return Err(error),
            }
        };
        let addresses = current
            .iter()
            .chain(dns.iter().flat_map(|answer| &answer.addresses))
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|address| {
                let (exit, rule_id) = plan
                    .as_ref()
                    .map_or((DestinationExit::System, None), |plan| {
                        destination_exit(plan, address)
                    });
                DestinationAddress {
                    address,
                    exit,
                    rule_id,
                    current: current.contains(&address),
                }
            })
            .collect();
        Ok(DestinationReport {
            host,
            active: plan.is_some(),
            addresses,
            dns,
            stopped: self.state.lock().await.primary.stopped.clone(),
        })
    }

    /// Adds the addresses seen since the last apply, which this preview then
    /// submits for approval. While routing is off there is no such apply.
    async fn with_observed_answers(
        &self,
        profile: &Profile,
        answers: ResolutionSnapshot,
    ) -> ResolutionSnapshot {
        let active = self.state.lock().await.applied.is_some();
        let mut observed = self.observed.lock().await;
        if !active {
            observed.forget();
        }
        observed.record(profile, &answers);
        let extended = observed.extend(profile, &answers);
        // A remembered address must never refuse a profile that is fine now.
        if check_application_blocks(profile, &extended).is_err() {
            return answers;
        }
        extended
    }

    async fn observe_preview(
        &self,
        profile: &Profile,
        resolutions: &ResolutionSnapshot,
    ) -> Result<RoutingPreview, DaemonError> {
        let observed = self
            .helper
            .inspect()
            .await?
            .observed_connected_networks
            .ok_or_else(|| {
                DaemonError::new(
                    "DAEMON_PREVIEW_UNAVAILABLE",
                    "the helper could not observe connected networks, so this profile's local-network impact is unknown; nothing was applied",
                )
            })?;
        Ok(routing_preview(profile, resolutions, &observed))
    }

    async fn apply_previewed(
        &self,
        profile: Profile,
        preview: RoutingPreview,
    ) -> Result<ApplyProfileResult, DaemonError> {
        self.ensure_reconciled().await.result?;
        let _mutation = self.mutation.lock().await;
        let stale = || {
            DaemonError::new(
                "DAEMON_PREVIEW_STALE",
                "routing preview expired or changed; preview the profile again",
            )
        };
        let snapshot = {
            let mut previews = self.previews.lock().await;
            previews.retain(|item| item.issued.elapsed() < PREVIEW_LIFETIME);
            let index = previews
                .iter()
                .rposition(|item| item.preview == preview)
                .ok_or_else(stale)?;
            previews.remove(index).ok_or_else(stale)?
        };
        if policy_hash(&profile, &snapshot.resolutions) != preview.policy_hash
            || self
                .observe_preview(&profile, &snapshot.resolutions)
                .await?
                != preview
            || snapshot.issued.elapsed() >= PREVIEW_LIFETIME
        {
            return Err(stale());
        }
        self.apply_profile_locked(profile, Some(snapshot)).await
    }

    pub async fn apply_profile(&self, profile: Profile) -> Result<ApplyProfileResult, DaemonError> {
        self.ensure_reconciled().await.result?;
        let _mutation = self.mutation.lock().await;
        self.apply_profile_locked(profile, None).await
    }

    async fn apply_profile_locked(
        &self,
        profile: Profile,
        approved: Option<PreviewSnapshot>,
    ) -> Result<ApplyProfileResult, DaemonError> {
        let previous = self.state.lock().await.applied_profile.clone();
        let mut rolled_back = None;
        let result = self
            .apply_profile_transaction(profile.clone(), approved, &mut rolled_back)
            .await;
        match &result {
            Ok(_) => {
                if let Some(usage) = &self.usage {
                    usage.reset_runtime();
                    usage.request_sample();
                }
                self.record_usage(EventKind::ProfileApplied {
                    profile: profile.name.clone(),
                })
                .await;
                for rule in profile.rules.iter().filter(|rule| rule.enabled) {
                    if !previous.as_ref().is_some_and(|old| {
                        old.rules
                            .iter()
                            .any(|prior| prior.id == rule.id && prior.enabled)
                    }) {
                        self.record_usage(EventKind::RuleApplied {
                            rule_id: rule.id.clone(),
                        })
                        .await;
                    }
                }
            }
            Err(error) => {
                self.record_usage(EventKind::ApplyFailed {
                    code: error.code().to_owned(),
                    message: error.message().to_owned(),
                    rolled_back,
                })
                .await
            }
        }
        result
    }

    async fn apply_profile_transaction(
        &self,
        profile: Profile,
        approved: Option<PreviewSnapshot>,
        rolled_back: &mut Option<bool>,
    ) -> Result<ApplyProfileResult, DaemonError> {
        if let Err(error) = validate_profile(&profile) {
            let error = DaemonError::validation(format!("{error:?}"));
            self.record_failure(error.clone()).await;
            return Err(error);
        }
        if let Err(error) = self.require_helper_protocol().await {
            self.record_failure(error.clone()).await;
            return Err(error);
        }
        // Saved desired configuration is distinct from what becomes active.
        if let Err(error) = self.config.save(Some(&profile)) {
            self.record_failure(error.clone()).await;
            return Err(error);
        }

        let expected_generation = {
            let mut state = self.state.lock().await;
            state.desired = Some(profile.clone());
            state.health = HealthReport::applying();
            state.generation
        };
        let resolved = match &approved {
            Some(snapshot) => Ok(snapshot.resolutions.clone()),
            None => self.resolve_sites(&profile).await,
        };
        let resolutions = match resolved {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.record_failure(error.clone()).await;
                return Err(error);
            }
        };
        let activation = RuntimeActivation {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            profile: profile.clone(),
            resolutions: resolutions.clone(),
            expected_generation,
        };
        // The helper rechecks the approved impact after authorization
        // and compiles the plan itself from its fresh topology.
        let activation_result = match approved {
            Some(snapshot) => {
                self.helper
                    .activate_previewed(&activation, &snapshot.preview)
                    .await
            }
            None => self.helper.activate_runtime(&activation).await,
        };
        let response = match activation_result {
            Ok(response) => response,
            Err(error) => {
                self.record_failure(error.clone()).await;
                return Err(error);
            }
        };
        let expected_policy = policy_hash(&profile, &resolutions);
        let plan = response.plan;
        let matches_request = response
            .status
            .grant
            .as_ref()
            .is_some_and(|grant| grant.policy_hash == expected_policy)
            && plan.unmatched_traffic == profile.routing.unmatched_traffic
            && runtime_mode_pairs(&response.status, &plan)
            && plan.profile_id == profile.id
            && plan.generation > expected_generation
            && response.status.generation == plan.generation;
        if !matches_request {
            let error = DaemonError::new(
                "DAEMON_HELPER_RESPONSE_MISMATCH",
                "privileged helper armed a runtime that does not match the requested profile",
            );
            self.restore_runtime_receipt(&response.rollback_receipt, rolled_back)
                .await?;
            self.record_rolled_back_failure(error.clone()).await;
            return Err(error);
        }

        let verified = match self
            .inspect_runtime(Some(&profile), &plan, &expected_policy)
            .await
        {
            Ok(verified) if kernel_resources_match_plan(&verified.health) => verified,
            Ok(verified) => {
                let error = DaemonError::new(
                    "DAEMON_HEALTH_VERIFICATION_FAILED",
                    "live kernel state did not match the applied plan",
                );
                self.restore_runtime_receipt(&response.rollback_receipt, rolled_back)
                    .await?;
                self.record_verification_failure(error.clone(), verified.health)
                    .await;
                return Err(error);
            }
            Err(error) => {
                let error = if error.code() == "DAEMON_NEEDS_AUTHORIZATION" {
                    error
                } else {
                    DaemonError::new(
                        "DAEMON_HEALTH_INSPECTION_FAILED",
                        format!("could not inspect live kernel health: {}", error.message()),
                    )
                };
                self.restore_runtime_receipt(&response.rollback_receipt, rolled_back)
                    .await?;
                self.record_rolled_back_failure(error.clone()).await;
                return Err(error);
            }
        };

        let result = ApplyProfileResult {
            generation: plan.generation,
            plan_hash: plan.content_hash(),
        };
        {
            let mut state = self.state.lock().await;
            state.applied = Some(AppliedKernelState::from_plan(&verified.plan));
            state.applied_profile = Some(profile);
            self.observed.lock().await.applied();
            state.dns_warning = None;
            state.generation = verified.plan.generation;
            state.health = verified.health.clone();
            state.primary = verified.runtime.clone();
            state.last_error = None;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::StateChanged {
                sequence,
                generation: verified.plan.generation,
                health: verified.health,
            });
        }
        Ok(result)
    }

    /// Inspects and pairs the helper's state with a plan it just reported.
    /// A newer generation of the same grant (an automatic refresh in between)
    /// is accepted and verified instead of being treated as a mismatch.
    async fn inspect_runtime(
        &self,
        profile: Option<&Profile>,
        plan: &KernelPlan,
        expected_policy: &PlanHash,
    ) -> Result<VerifiedRuntime, DaemonError> {
        let inspected = self.helper.inspect().await?;
        let same_grant = inspected
            .runtime
            .grant
            .as_ref()
            .is_some_and(|grant| grant.policy_hash == *expected_policy);
        let live = inspected.applied_plan.clone().filter(|live| {
            Some(live.generation) == inspected.generation
                && Some(live.content_hash()) == inspected.plan_hash
                && inspected.runtime.generation == live.generation
                && runtime_mode_pairs(&inspected.runtime, live)
                && (live == plan || (same_grant && live.generation > plan.generation))
        });
        let Some(live) = live else {
            return Err(DaemonError::new(
                "DAEMON_HELPER_RESPONSE_MISMATCH",
                "helper inspection does not pair with the reported runtime generation",
            ));
        };
        let snapshot = match profile {
            Some(profile) => {
                let topology = self.topology.snapshot(profile).await?;
                inspected.snapshot.with_topology(&topology)
            }
            None => inspected.snapshot,
        };
        Ok(VerifiedRuntime {
            health: evaluate_health(Some(&live), &snapshot),
            plan: live,
            runtime: inspected.runtime,
        })
    }

    async fn restore_runtime_receipt(
        &self,
        receipt: &str,
        rolled_back: &mut Option<bool>,
    ) -> Result<(), DaemonError> {
        let result = self.helper.restore_runtime(receipt).await;
        *rolled_back = Some(result.is_ok());
        if let Err(error) = result {
            // A newer helper commit makes the receipt ineligible; it is never
            // overwritten from here.
            let error = DaemonError::new(
                "DAEMON_KERNEL_ROLLBACK_FAILED",
                format!("failed to restore the previous runtime: {error}"),
            );
            self.record_kernel_restore_failure(error.clone()).await;
            return Err(error);
        }
        // The restored policy is a new helper generation. Adopt it now: the
        // next activation must name it, and the caller records its failure on
        // top of the state that is really applied.
        self.follow_runtime_locked(None).await;
        Ok(())
    }

    /// Observes DNS rotation. New addresses join the active rules only when
    /// the user approved a profile that allows it; otherwise they are reported.
    pub async fn check_domain_answers(&self) {
        let Some(mut armed) = self.armed_domain_policy().await else {
            return;
        };
        // Never hold the mutation lock during host resolution.
        let answers = self.resolve_sites(&armed.profile).await;
        if let Ok(answers) = &answers {
            self.observed.lock().await.record(&armed.profile, answers);
            if self.add_new_addresses(&armed, answers).await {
                let Some(extended) = self.armed_domain_policy().await else {
                    return;
                };
                armed = extended;
            }
        }
        let warning = match answers {
            Ok(answers) => {
                // Rotating answers that the active rules still cover change
                // nothing; only an address outside them is worth a notice.
                let unrouted = armed
                    .plan
                    .unrouted_domain_addresses(&armed.profile, &answers);
                (!unrouted.is_empty()).then(|| {
                    let detail = unrouted
                        .iter()
                        .map(|(domain, addresses)| {
                            let addresses = addresses
                                .iter()
                                .map(|address| address.addr().to_string())
                                .collect::<Vec<_>>();
                            format!("{domain}: {}", addresses.join(", "))
                        })
                        .collect::<Vec<_>>();
                    Diagnostic::new(
                        DiagnosticCode::DnsAnswersChanged,
                        "Current addresses are not in the active rules",
                        detail.join("\n"),
                        Severity::Warning,
                        DiagnosticSubject::Policy,
                        Some(SuggestedAction::new("Preview and reapply the profile.")),
                    )
                    .about_domains(unrouted.into_keys().collect())
                })
            }
            Err(_) => Some(Diagnostic::new(
                DiagnosticCode::DnsLookupFailed,
                "Domain lookup failed",
                "The last authorized addresses are still in use. RouteLane will retry.",
                Severity::Warning,
                DiagnosticSubject::Policy,
                None,
            )),
        };
        let _mutation = self.mutation.lock().await;
        let mut state = self.state.lock().await;
        if !armed.is_current(&state) || state.dns_warning == warning {
            return;
        }
        state.dns_warning = warning;
        let sequence = advance_event_sequence(&mut state);
        let _ = self.events.send(DaemonEvent::StateChanged {
            sequence,
            generation: armed.generation,
            health: state.with_dns_warning(state.health.clone()),
        });
    }

    /// The armed policy, if it routes any site by name.
    async fn armed_domain_policy(&self) -> Option<ArmedPolicy> {
        let state = self.state.lock().await;
        let profile = state.applied_profile.as_ref()?;
        let routes_domains = profile
            .rules
            .iter()
            .any(|rule| rule.enabled && matches!(rule.target, RuleTarget::Domain(_)));
        (routes_domains && state.primary.phase == RuntimePhase::Armed).then_some(())?;
        Some(ArmedPolicy {
            profile: profile.clone(),
            plan: state.applied.as_ref()?.plan().clone(),
            generation: state.generation,
            policy: state.primary.grant.as_ref()?.policy_hash,
        })
    }

    /// Offers uncovered addresses to the helper, which decides what may join.
    /// True when the active policy changed. A refusal is no failure for the
    /// user: the addresses are then reported as before.
    async fn add_new_addresses(&self, armed: &ArmedPolicy, answers: &ResolutionSnapshot) -> bool {
        if !armed.profile.routing.automatic_addresses {
            return false;
        }
        let mut addresses = ResolutionSnapshot::empty();
        for (rule, mut missing) in armed.plan.unrouted_rule_addresses(&armed.profile, answers) {
            missing.retain(|address| is_public_address(address.addr()));
            if rule.routes_site() && !missing.is_empty() {
                addresses.insert(rule.id.clone(), missing);
            }
        }
        if addresses.is_empty() {
            return false;
        }
        let _mutation = self.mutation.lock().await;
        if !armed.is_current(&*self.state.lock().await) {
            return false;
        }
        let extension = AddressExtension {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            expected_generation: armed.generation,
            addresses,
        };
        let added = match self.helper.extend_addresses(&extension).await {
            Ok(response) => response.added,
            Err(error) => {
                eprintln!("routelane daemon could not add new site addresses: {error}");
                return false;
            }
        };
        if added.is_empty() {
            return false;
        }
        self.follow_runtime_locked(None).await;
        let mut count = 0;
        let mut domains = Vec::new();
        for rule in &armed.profile.rules {
            if let (RuleTarget::Domain(domain), Some(new)) =
                (&rule.target, added.addresses(&rule.id))
            {
                count += new.len();
                domains.push(domain.clone());
            }
        }
        domains.sort();
        domains.dedup();
        self.record_usage(EventKind::AddressesAdded { domains, count })
            .await;
        true
    }

    /// A helper `RuntimeChanged` announcement (or a resync after the helper
    /// restarted). It only says that something changed, possibly a while ago:
    /// the status is re-read and paired with Inspect before it is published.
    pub async fn on_runtime_changed(&self, announced: RuntimeStatus) {
        self.follow_runtime(Some(announced)).await;
    }

    /// Re-reads the helper after it (re)appeared on the bus or at startup.
    pub async fn resync_runtime(&self) {
        // Restore the authorized profile even without a connected GUI.
        let reconciliation = self.ensure_reconciled().await;
        if reconciliation.first_wave || reconciliation.result.is_err() {
            return;
        }
        self.follow_runtime(None).await;
    }

    async fn follow_runtime(&self, announced: Option<RuntimeStatus>) {
        let _mutation = self.mutation.lock().await;
        self.follow_runtime_locked(announced).await;
    }

    /// Adopts what Inspect reports. The caller holds the mutation lock, so no
    /// operation of this daemon is in flight and Inspect is never older than
    /// the daemon's own state: a lower generation means that the helper was
    /// cleaned (and possibly armed again) by another client.
    async fn follow_runtime_locked(&self, announced: Option<RuntimeStatus>) {
        let (profile, current_generation) = {
            let state = self.state.lock().await;
            (state.applied_profile.clone(), state.generation)
        };
        let late = announced.is_some_and(|status| status.generation < current_generation);
        let inspected = match self.helper.inspect().await {
            Ok(inspected) => inspected,
            Err(error) => {
                self.record_failure(DaemonError::new(
                    "DAEMON_HEALTH_INSPECTION_FAILED",
                    format!("could not inspect helper after a runtime change: {error}"),
                ))
                .await;
                return;
            }
        };
        let paired = inspected.applied_plan.clone().filter(|live| {
            Some(live.generation) == inspected.generation
                && Some(live.content_hash()) == inspected.plan_hash
                && inspected.runtime.generation == live.generation
                && runtime_mode_pairs(&inspected.runtime, live)
        });
        if inspected.holds_nothing() {
            self.adopt_removed_runtime(inspected).await;
            return;
        }
        let mut state = self.state.lock().await;
        if late && inspected.runtime == state.primary {
            return;
        }
        if paired.is_none() || state.primary.grant != inspected.runtime.grant {
            state.applied_profile = None;
            state.dns_warning = None;
        }
        let health = match &paired {
            Some(plan) => {
                let snapshot = match &profile {
                    Some(profile) => match self.topology.snapshot(profile).await {
                        Ok(topology) => inspected.snapshot.with_topology(&topology),
                        Err(_) => inspected.snapshot.clone(),
                    },
                    None => inspected.snapshot.clone(),
                };
                let mut health = evaluate_health(Some(plan), &snapshot);
                if inspected.runtime.phase != RuntimePhase::Armed
                    && health.state == HealthState::Healthy
                {
                    health = HealthReport::from_parts(
                        HealthState::Degraded,
                        health.lanes,
                        health.diagnostics,
                    );
                }
                state.applied = Some(AppliedKernelState::from_plan(plan));
                state.generation = plan.generation;
                health
            }
            None => HealthReport::from_parts(HealthState::Degraded, Default::default(), vec![]),
        };
        let runtime_events = self
            .usage
            .as_ref()
            .map(|usage| usage.runtime_change(&state.primary, &inspected.runtime))
            .unwrap_or_default();
        state.health = health;
        state.primary = inspected.runtime;
        let sequence = advance_event_sequence(&mut state);
        let _ = self.events.send(DaemonEvent::PrimaryChanged {
            sequence,
            generation: state.generation,
            primary: state.primary.clone(),
        });
        drop(state);
        if let Some(usage) = &self.usage {
            usage.request_sample();
        }
        for event in runtime_events {
            self.record_usage(event).await;
        }
    }

    /// The helper holds no policy any more, whoever removed it. Its next
    /// activation starts from generation zero; resources left without a plan
    /// are reported for the guided recovery.
    async fn adopt_removed_runtime(&self, inspected: InspectResponse) {
        let runtime = inspected.runtime.clone();
        let runtime_events = {
            let mut state = self.state.lock().await;
            state.applied = None;
            state.applied_profile = None;
            state.dns_warning = None;
            state.generation = 0;
            self.usage
                .as_ref()
                .map(|usage| usage.runtime_change(&state.primary, &runtime))
                .unwrap_or_default()
        };
        if let Err(error) = self.adopt_inspected(inspected).await {
            // Later operations must meet the same refusal, not a passed gate.
            let mut gate = self.reconciliation.lock().await;
            gate.completed = false;
            gate.last_result = Some(Err(error));
        }
        {
            let mut state = self.state.lock().await;
            state.primary = runtime;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::PrimaryChanged {
                sequence,
                generation: state.generation,
                primary: state.primary.clone(),
            });
        }
        for event in runtime_events {
            self.record_usage(event).await;
        }
    }

    pub async fn set_rule_enabled(
        &self,
        profile_id: ProfileId,
        rule_id: RuleId,
        enabled: bool,
    ) -> Result<ApplyProfileResult, DaemonError> {
        self.ensure_reconciled().await.result?;
        let _mutation = self.mutation.lock().await;
        let mut profile =
            self.state.lock().await.desired.clone().ok_or_else(|| {
                DaemonError::new("DAEMON_PROFILE_NOT_FOUND", "no profile is stored")
            })?;
        if profile.id != profile_id {
            return Err(DaemonError::new(
                "DAEMON_PROFILE_NOT_FOUND",
                "requested profile is not stored",
            ));
        }
        let rule = profile
            .rules
            .iter_mut()
            .find(|rule| rule.id == rule_id)
            .ok_or_else(|| {
                DaemonError::new("DAEMON_RULE_NOT_FOUND", "requested rule is not stored")
            })?;
        rule.enabled = enabled;
        self.apply_profile_locked(profile, None).await
    }

    pub async fn deactivate(&self) -> Result<(), DaemonError> {
        let _mutation = self.mutation.lock().await;
        if let Err(error) = self.require_helper_protocol().await {
            self.record_failure(error.clone()).await;
            return Err(error);
        }
        if let Err(error) = self.ensure_reconciled().await.result {
            // A validated plan with missing live resources must remain removable.
            // The authorized helper still checks exact ownership before deleting.
            if error.code() != "DAEMON_LEGACY_CLEANUP_REQUIRED"
                && (error.code() != "DAEMON_RECONCILIATION_FAILED"
                    || self.state.lock().await.applied.is_none())
            {
                return Err(error);
            }
        }
        if let Err(error) = self.helper.cleanup().await {
            self.record_failure(error.clone()).await;
            return Err(error);
        }
        {
            let mut gate = self.reconciliation.lock().await;
            gate.completed = true;
            gate.last_result = Some(Ok(()));
        }
        {
            let mut state = self.state.lock().await;
            state.applied = None;
            state.applied_profile = None;
            state.dns_warning = None;
            // Cleanup removed the helper's current plan, so its next activation
            // expects generation zero. event_sequence still orders UI updates.
            state.generation = 0;
            state.health = HealthReport::inactive();
            state.primary = RuntimeStatus::default();
            state.last_error = None;
            let generation = state.generation;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::StateChanged {
                sequence,
                generation,
                health: HealthReport::inactive(),
            });
        }
        if let Some(usage) = &self.usage {
            usage.reset_runtime();
        }
        self.record_usage(EventKind::ProfileDeactivated).await;
        Ok(())
    }

    pub async fn recover_orphaned_resources(&self) -> Result<OrphanRecoveryResult, DaemonError> {
        let _mutation = self.mutation.lock().await;
        let recoverable = self
            .state
            .lock()
            .await
            .last_error
            .as_ref()
            .is_some_and(|error| error.code == "DAEMON_ORPHANED_RESOURCES");
        if !recoverable {
            return Err(DaemonError::new(
                "DAEMON_ORPHAN_RECOVERY_UNAVAILABLE",
                "orphan recovery requires a detected orphaned-resource conflict",
            ));
        }
        self.require_helper_protocol().await?;
        let recovered = self.helper.recover_orphaned_resources().await?;
        {
            let mut gate = self.reconciliation.lock().await;
            *gate = ReconciliationGate::default();
            self.reconciliation_attempts.store(0, Ordering::Release);
        }
        {
            let mut state = self.state.lock().await;
            state.applied = None;
            state.applied_profile = None;
            state.dns_warning = None;
            state.generation = 0;
            state.last_error = None;
        }
        self.ensure_reconciled().await.result?;
        Ok(OrphanRecoveryResult {
            cleaned: recovered.cleaned,
        })
    }

    /// Read-only preflight before any desired-profile save or helper
    /// mutation. A mismatch is reported as is: no retry, no downgrade.
    async fn require_helper_protocol(&self) -> Result<(), DaemonError> {
        match self.helper.runtime_protocol_version().await? {
            RUNTIME_PROTOCOL_VERSION => Ok(()),
            _ => Err(DaemonError::protocol_mismatch()),
        }
    }

    async fn record_failure(&self, error: DaemonError) {
        let ipc_error = IpcError::from(error.clone());
        {
            let mut state = self.state.lock().await;
            let health_state = if error.code == "DAEMON_NEEDS_AUTHORIZATION" {
                HealthState::NeedsAuthorization
            } else if state.applied.is_some() {
                HealthState::Degraded
            } else {
                HealthState::Failed
            };
            let health = HealthReport::from_parts(health_state, Default::default(), vec![]);
            state.health = health.clone();
            state.last_error = Some(ipc_error.clone());
            let generation = state.generation;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::OperationFailed {
                sequence,
                generation,
                health,
                error: ipc_error,
            });
        }
    }

    async fn record_rolled_back_failure(&self, error: DaemonError) {
        let ipc_error = IpcError::from(error.clone());
        {
            let mut state = self.state.lock().await;
            let health_state = if error.code == "DAEMON_NEEDS_AUTHORIZATION" {
                HealthState::NeedsAuthorization
            } else if state.applied.is_some() {
                HealthState::Degraded
            } else {
                HealthState::Failed
            };
            let health = HealthReport::failure(
                health_state,
                DiagnosticCode::PolicyApplyRolledBack,
                DiagnosticSubject::Policy,
                "RouteLane restored the previous policy",
                format!("{}: {}", error.code, error.message),
                Some(SuggestedAction::new(
                    "Review the technical detail and retry the operation.",
                )),
            );
            state.health = health.clone();
            state.last_error = Some(ipc_error.clone());
            let generation = state.generation;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::OperationFailed {
                sequence,
                generation,
                health,
                error: ipc_error,
            });
        }
    }

    async fn record_kernel_restore_failure(&self, error: DaemonError) {
        let ipc_error = IpcError::from(error);
        {
            let mut state = self.state.lock().await;
            let health = HealthReport::failure(
                HealthState::Failed,
                DiagnosticCode::RoutingResourceConflict,
                DiagnosticSubject::Policy,
                "RouteLane could not restore the previous kernel policy",
                ipc_error.message.clone(),
                Some(SuggestedAction::new(
                    "Stop policy changes and inspect privileged helper state.",
                )),
            );
            state.health = health.clone();
            state.last_error = Some(ipc_error.clone());
            let generation = state.generation;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::OperationFailed {
                sequence,
                generation,
                health,
                error: ipc_error,
            });
        }
    }

    async fn record_verification_failure(&self, error: DaemonError, mut report: HealthReport) {
        let ipc_error = IpcError::from(error);
        {
            let mut state = self.state.lock().await;
            let health_state = if state.applied.is_some() {
                HealthState::Degraded
            } else {
                HealthState::Failed
            };
            report.state = health_state;
            report.diagnostics.push(Diagnostic::new(
                DiagnosticCode::PolicyApplyRolledBack,
                "Applied policy failed live verification",
                ipc_error.message.clone(),
                if health_state == HealthState::Failed {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                DiagnosticSubject::Policy,
                Some(SuggestedAction::new(
                    "Reapply the profile after resolving the reported health diagnostics.",
                )),
            ));
            report = HealthReport::from_parts(report.state, report.lanes, report.diagnostics);
            state.health = report.clone();
            state.last_error = Some(ipc_error.clone());
            let generation = state.generation;
            let sequence = advance_event_sequence(&mut state);
            let _ = self.events.send(DaemonEvent::OperationFailed {
                sequence,
                generation,
                health: report,
                error: ipc_error,
            });
        }
    }

    /// `None` when the helper no longer holds any policy.
    async fn inspect_plan_health(
        &self,
        profile: Option<&Profile>,
        plan: &KernelPlan,
    ) -> Result<Option<(HealthReport, RuntimeStatus)>, DaemonError> {
        let inspected = self.helper.inspect().await?;
        if inspected.holds_nothing() {
            return Ok(None);
        }
        let mut runtime = inspected.runtime;
        // A runtime is reported Armed only for the exact plan the daemon verified.
        let unpaired = inspected.generation != Some(plan.generation)
            || inspected.plan_hash != Some(plan.content_hash())
            || runtime.generation != plan.generation;
        if unpaired && runtime.phase == RuntimePhase::Armed {
            runtime.phase = RuntimePhase::Degraded;
            runtime.last_error =
                Some("helper state does not pair with the verified applied plan".to_owned());
        }
        let snapshot = match profile {
            Some(profile) => {
                let topology = self.topology.snapshot(profile).await?;
                inspected.snapshot.with_topology(&topology)
            }
            None => inspected.snapshot,
        };
        Ok(Some((evaluate_health(Some(plan), &snapshot), runtime)))
    }

    async fn current_status(&self) -> crate::ipc::DaemonStatus {
        let reconciliation = self.ensure_reconciled().await;
        if reconciliation.first_wave || reconciliation.result.is_err() {
            return self.state.lock().await.status();
        }
        let (base, profile, plan) = {
            let state = self.state.lock().await;
            (
                state.clone(),
                state.applied_profile.clone(),
                state.applied.as_ref().map(|applied| applied.plan().clone()),
            )
        };
        let mut primary = base.primary.clone();
        let health = match plan.as_ref() {
            None => HealthReport::inactive(),
            Some(plan) => match self.inspect_plan_health(profile.as_ref(), plan).await {
                Ok(None) => {
                    // Cleaned by another client and its announcement missed.
                    // During an own operation the state is settled there.
                    if let Ok(_mutation) = self.mutation.try_lock() {
                        self.follow_runtime_locked(None).await;
                        return self.state.lock().await.status();
                    }
                    primary = RuntimeStatus::default();
                    HealthReport::inactive()
                }
                Ok(Some((report, runtime))) => {
                    primary = runtime;
                    if primary.phase != RuntimePhase::Armed
                        && primary.grant.is_some()
                        && report.state == HealthState::Healthy
                    {
                        HealthReport::from_parts(
                            HealthState::Degraded,
                            report.lanes,
                            report.diagnostics,
                        )
                    } else {
                        report
                    }
                }
                Err(error) => {
                    let state = if error.code() == "DAEMON_NEEDS_AUTHORIZATION" {
                        HealthState::NeedsAuthorization
                    } else {
                        HealthState::Degraded
                    };
                    HealthReport::failure(
                        state,
                        DiagnosticCode::NftablesFeatureMissing,
                        DiagnosticSubject::HealthInspection,
                        "RouteLane could not inspect live policy health",
                        error.to_string(),
                        Some(SuggestedAction::new(
                            "Authorize or restore the privileged helper, then retry.",
                        )),
                    )
                }
            },
        };
        let mut status = base.status();
        status.health = base.with_dns_warning(health);
        status.primary = primary;
        status
    }

    async fn ensure_reconciled(&self) -> ReconciliationOutcome {
        let observed_attempts = self.reconciliation_attempts.load(Ordering::Acquire);
        let mut gate = self.reconciliation.lock().await;
        if gate.attempts > observed_attempts {
            return ReconciliationOutcome {
                result: gate
                    .last_result
                    .clone()
                    .expect("a completed reconciliation attempt has a result"),
                first_wave: true,
            };
        }
        if gate.completed {
            return ReconciliationOutcome {
                result: Ok(()),
                first_wave: false,
            };
        }

        let result = self.reconcile_from_helper().await;
        gate.attempts = gate
            .attempts
            .checked_add(1)
            .expect("reconciliation attempt counter exhausted");
        gate.completed = result.is_ok();
        gate.last_result = Some(result.clone());
        let completed_attempts = gate.attempts;
        drop(gate);
        self.reconciliation_attempts
            .store(completed_attempts, Ordering::Release);
        ReconciliationOutcome {
            result,
            first_wave: true,
        }
    }

    async fn reconcile_from_helper(&self) -> Result<(), DaemonError> {
        let inspected = match self.helper.inspect().await {
            Ok(inspected) => inspected,
            Err(error) => {
                let error = if error.code() == "DAEMON_NEEDS_AUTHORIZATION" {
                    error
                } else {
                    DaemonError::new(
                        "DAEMON_RECONCILIATION_FAILED",
                        format!(
                            "could not inspect persisted helper state: {}",
                            error.message()
                        ),
                    )
                };
                let health_state = if error.code() == "DAEMON_NEEDS_AUTHORIZATION" {
                    HealthState::NeedsAuthorization
                } else {
                    HealthState::Failed
                };
                let health = HealthReport::failure(
                    health_state,
                    DiagnosticCode::RoutingResourceConflict,
                    DiagnosticSubject::HealthInspection,
                    "RouteLane could not reconcile persisted routing state",
                    error.to_string(),
                    Some(SuggestedAction::new(
                        "Authorize or repair the privileged helper before changing policy.",
                    )),
                );
                let mut state = self.state.lock().await;
                state.health = health;
                state.last_error = Some(IpcError::from(error.clone()));
                return Err(error);
            }
        };
        self.adopt_inspected(inspected).await
    }

    async fn adopt_inspected(&self, inspected: InspectResponse) -> Result<(), DaemonError> {
        if inspected
            .diagnostics
            .iter()
            .any(|d| d.starts_with("DAEMON_LEGACY_CLEANUP_REQUIRED:"))
        {
            return self.record_reconciliation_drift_with_code(None,
                "DAEMON_LEGACY_CLEANUP_REQUIRED",
                "validated legacy RouteLane state requires authorized cleanup before activation").await;
        }
        let Some(plan) = inspected.applied_plan else {
            if inspected.generation.is_some()
                || inspected.plan_hash.is_some()
                || inspected.routelane_table_present
            {
                return self
                    .record_reconciliation_drift_with_code(
                        None,
                        "DAEMON_ORPHANED_RESOURCES",
                        "helper reported owned resources without a validated applied plan",
                    )
                    .await;
            }
            let mut state = self.state.lock().await;
            state.applied = None;
            state.applied_profile = None;
            state.generation = 0;
            state.health = HealthReport::inactive();
            state.primary = inspected.runtime;
            state.last_error = None;
            return Ok(());
        };

        if inspected.generation != Some(plan.generation)
            || inspected.plan_hash != Some(plan.content_hash())
            || !runtime_mode_pairs(&inspected.runtime, &plan)
        {
            return self
                .record_reconciliation_drift(
                    Some(&plan),
                    "helper applied-plan metadata does not match the validated plan",
                )
                .await;
        }

        let health = evaluate_health(Some(&plan), &inspected.snapshot);
        let candidate = {
            let state = self.state.lock().await;
            state
                .desired
                .as_ref()
                .filter(|profile| profile.id == plan.profile_id)
                .cloned()
        };
        // An edited profile can retain its ID. Require the privileged
        // record's profile identity; older helpers can prove only profiles
        // whose original resolution snapshot was empty.
        let applied_profile = candidate.filter(|profile| {
            kernel_resources_match_plan(&health)
                && inspected.runtime.grant.as_ref().is_some_and(|grant| {
                    policy_hash(profile, &ResolutionSnapshot::empty())
                        == inspected.applied_profile_hash.unwrap_or(grant.policy_hash)
                })
        });
        {
            let mut state = self.state.lock().await;
            state.applied = Some(AppliedKernelState::from_plan(&plan));
            state.applied_profile = applied_profile;
            state.generation = plan.generation;
            state.health = health.clone();
            // Runtime authority comes only from the helper, never user config.
            state.primary = inspected.runtime;
            state.last_error = None;
        }
        if kernel_resources_match_plan(&health) {
            Ok(())
        } else {
            self.record_reconciliation_drift(
                Some(&plan),
                "persisted helper plan does not exactly match live kernel state",
            )
            .await
        }
    }

    async fn record_reconciliation_drift(
        &self,
        plan: Option<&KernelPlan>,
        detail: &str,
    ) -> Result<(), DaemonError> {
        self.record_reconciliation_drift_with_code(plan, "DAEMON_RECONCILIATION_FAILED", detail)
            .await
    }

    async fn record_reconciliation_drift_with_code(
        &self,
        plan: Option<&KernelPlan>,
        code: &str,
        detail: &str,
    ) -> Result<(), DaemonError> {
        let error = DaemonError::new(code, detail);
        let mut state = self.state.lock().await;
        if let Some(plan) = plan {
            state.applied = Some(AppliedKernelState::from_plan(plan));
            state.generation = plan.generation;
        }
        state.health = HealthReport::failure(
            HealthState::Failed,
            DiagnosticCode::RoutingResourceConflict,
            DiagnosticSubject::HealthInspection,
            "Persisted routing state differs from the live kernel",
            detail,
            Some(SuggestedAction::new(
                "Inspect RouteLane-owned routes and rules before applying another profile.",
            )),
        );
        state.last_error = Some(IpcError::from(error.clone()));
        Err(error)
    }
}

/// The only connection that may be asked for `host`: that of the closest site
/// rule, if the applied profile wants it so.
fn own_connection(profile: &Profile, primary: &RuntimeStatus, host: &str) -> Option<LaneId> {
    if !profile.routing.rule_dns {
        return None;
    }
    let (_, rule) = profile
        .site_rules()
        .into_iter()
        .filter(|(name, _)| {
            host.strip_suffix(name.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
        .max_by_key(|(name, _)| name.len())?;
    rule_connection(&rule.action, primary.decision.as_ref()?)
}

/// What a DNS check was started for; a later answer applies only to that.
struct ArmedPolicy {
    profile: Profile,
    plan: KernelPlan,
    generation: u64,
    policy: PlanHash,
}

impl ArmedPolicy {
    fn is_current(&self, state: &DaemonState) -> bool {
        state.generation == self.generation
            && state.primary.phase == RuntimePhase::Armed
            && state.primary.grant.as_ref().map(|grant| grant.policy_hash) == Some(self.policy)
            && state.applied_profile.as_ref() == Some(&self.profile)
    }
}

struct VerifiedRuntime {
    plan: KernelPlan,
    health: HealthReport,
    runtime: RuntimeStatus,
}

#[derive(Debug, Clone)]
struct ReconciliationOutcome {
    result: Result<(), DaemonError>,
    first_wave: bool,
}

#[derive(Debug, Default)]
struct ReconciliationGate {
    attempts: u64,
    completed: bool,
    last_result: Option<Result<(), DaemonError>>,
}

fn advance_event_sequence(state: &mut DaemonState) -> u64 {
    state.event_sequence = state
        .event_sequence
        .checked_add(1)
        .expect("daemon event sequence exhausted");
    state.event_sequence
}

#[derive(Debug, Clone, Default)]
pub struct SystemTopologyProvider;

#[async_trait]
impl TopologyProvider for SystemTopologyProvider {
    async fn snapshot(&self, _profile: &Profile) -> Result<TopologySnapshot, DaemonError> {
        tokio::task::spawn_blocking(crate::backend::capture_system_topology)
            .await
            .map_err(|error| {
                DaemonError::topology(format!("kernel topology worker failed: {error}"))
            })?
            .map_err(|error| DaemonError::topology(error.to_string()))
    }
}

#[derive(Debug, Clone, Default)]
pub struct SystemResolutionProvider;

#[async_trait]
impl ResolutionProvider for SystemResolutionProvider {
    async fn snapshot(&self, profile: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
        self.snapshot_through(profile, &BTreeMap::new()).await
    }

    async fn snapshot_through(
        &self,
        profile: &Profile,
        connections: &BTreeMap<RuleId, String>,
    ) -> Result<ResolutionSnapshot, DaemonError> {
        let failed = |error: &dyn std::fmt::Display| DaemonError::resolution(error.to_string());
        let bus = if connections.is_empty() {
            None
        } else {
            Some(links::connect().await.map_err(|error| failed(&error))?)
        };
        let sites = profile
            .site_rules()
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        let mut snapshot = ResolutionSnapshot::empty();
        for rule in profile.rules.iter().filter(|rule| rule.enabled) {
            let RuleTarget::Domain(domain) = &rule.target else {
                continue;
            };
            let own = match (&bus, connections.get(&rule.id)) {
                (Some(bus), Some(interface)) => answer_through(bus, domain, interface, &sites)
                    .await
                    .map_err(|error| failed(&error))?,
                _ => None,
            };
            let answers = match own {
                Some(answers) => answers,
                None => resolve_domain(domain)
                    .await
                    .map_err(|error| failed(&error))?,
            };
            let mut addresses: Vec<_> = answers.into_iter().map(ip_host_network).collect();
            addresses.sort_unstable();
            addresses.dedup();
            snapshot.insert(rule.id.clone(), addresses);
        }
        Ok(snapshot)
    }

    async fn host_answers(&self, host: &str) -> Result<Vec<IpAddr>, DaemonError> {
        resolve_domain(host)
            .await
            .map_err(|error| DaemonError::resolution(error.to_string()))
    }

    async fn interface_answers(&self, host: &str, interfaces: &[String]) -> Vec<Vec<IpAddr>> {
        interface_answers(host, interfaces).await
    }
}

fn ip_host_network(address: IpAddr) -> ipnet::IpNet {
    ipnet::IpNet::from(address)
}

#[derive(Clone)]
pub struct SystemPrivilegedHelperClient {
    connection: zbus::Connection,
}

impl SystemPrivilegedHelperClient {
    pub async fn connect() -> Result<Self, DaemonError> {
        let connection = zbus::Connection::system()
            .await
            .map_err(|error| DaemonError::helper(format!("connect to system bus: {error}")))?;
        Ok(Self { connection })
    }

    async fn proxy(&self) -> Result<zbus::Proxy<'_>, DaemonError> {
        zbus::Proxy::new(
            &self.connection,
            HELPER_BUS_NAME,
            HELPER_OBJECT_PATH,
            HELPER_INTERFACE,
        )
        .await
        .map_err(|error| DaemonError::helper(format!("create helper proxy: {error}")))
    }

    async fn runtime_proxy(&self) -> Result<zbus::Proxy<'static>, DaemonError> {
        zbus::Proxy::new(
            &self.connection,
            HELPER_BUS_NAME,
            HELPER_OBJECT_PATH,
            HELPER2_INTERFACE,
        )
        .await
        .map_err(|error| DaemonError::helper(format!("create runtime helper proxy: {error}")))
    }

    /// Forwards helper `RuntimeChanged` announcements, and a resync whenever
    /// the helper (re)appears on the bus. Subscription happens before the
    /// caller takes its initial snapshot.
    /// `None` asks for a resync from Inspect (helper owner changed).
    pub async fn runtime_changes(
        &self,
    ) -> Result<tokio::sync::mpsc::Receiver<Option<RuntimeStatus>>, DaemonError> {
        let proxy = self.runtime_proxy().await?;
        let mut signals = proxy
            .receive_signal("RuntimeChanged")
            .await
            .map_err(|error| DaemonError::helper(format!("subscribe to helper: {error}")))?;
        let mut owners = proxy
            .receive_owner_changed()
            .await
            .map_err(|error| DaemonError::helper(format!("watch helper owner: {error}")))?;
        let (sender, receiver) = tokio::sync::mpsc::channel(8);
        tokio::spawn(async move {
            loop {
                let change = tokio::select! {
                    message = next_item(&mut signals) => {
                        let Some(message) = message else { return };
                        let decoded = message
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .and_then(|json| serde_json::from_str::<RuntimeStatus>(&json).ok());
                        match decoded {
                            Some(status) => Some(status),
                            None => continue,
                        }
                    }
                    owner = next_item(&mut owners) => {
                        if owner.is_none() { return }
                        // Resync from Inspect; a missing helper is not "inactive".
                        None
                    }
                };
                if sender.send(change).await.is_err() {
                    return;
                }
            }
        });
        Ok(receiver)
    }
}

#[async_trait]
impl PrivilegedHelperClient for SystemPrivilegedHelperClient {
    async fn runtime_protocol_version(&self) -> Result<u32, DaemonError> {
        let proxy = self.runtime_proxy().await?;
        proxy
            .call("GetRuntimeProtocol", &())
            .await
            .map_err(|error| runtime_call_error("GetRuntimeProtocol", error))
    }

    async fn activate_previewed(
        &self,
        activation: &RuntimeActivation,
        preview: &RoutingPreview,
    ) -> Result<RuntimeApplyResponse, DaemonError> {
        let activation_json = serde_json::to_string(activation)
            .map_err(|error| DaemonError::helper(format!("encode activation: {error}")))?;
        let preview_json = serde_json::to_string(preview)
            .map_err(|error| DaemonError::helper(format!("encode preview: {error}")))?;
        let proxy = self.runtime_proxy().await?;
        let response_json: String = proxy
            .call("ActivatePreviewed", &(activation_json.as_str(), preview_json.as_str()))
            .await
            .map_err(|error| match &error {
                zbus::Error::MethodError(_, Some(message), _)
                    if message == "privileged backend failed: routing preview changed after authorization" =>
                {
                    DaemonError::new("DAEMON_PREVIEW_STALE", "routing preview changed after authorization; preview the profile again")
                }
                _ => runtime_call_error("ActivatePreviewed", error),
            })?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode ActivatePreviewed response: {error}"))
        })
    }

    async fn activate_runtime(
        &self,
        activation: &RuntimeActivation,
    ) -> Result<RuntimeApplyResponse, DaemonError> {
        let activation_json = serde_json::to_string(activation)
            .map_err(|error| DaemonError::helper(format!("encode activation: {error}")))?;
        let proxy = self.runtime_proxy().await?;
        let response_json: String = proxy
            .call("ActivateRuntime", &(activation_json.as_str(),))
            .await
            .map_err(|error| runtime_call_error("ActivateRuntime", error))?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode ActivateRuntime response: {error}"))
        })
    }

    async fn extend_addresses(
        &self,
        extension: &AddressExtension,
    ) -> Result<AddressExtensionResponse, DaemonError> {
        let extension_json = serde_json::to_string(extension)
            .map_err(|error| DaemonError::helper(format!("encode addresses: {error}")))?;
        let proxy = self.runtime_proxy().await?;
        let response_json: String = proxy
            .call("ExtendAddresses", &(extension_json.as_str(),))
            .await
            .map_err(|error| runtime_call_error("ExtendAddresses", error))?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode ExtendAddresses response: {error}"))
        })
    }

    async fn set_stopped_connections(
        &self,
        request: &StopRequest,
    ) -> Result<RuntimeStatus, DaemonError> {
        let request_json = serde_json::to_string(request)
            .map_err(|error| DaemonError::helper(format!("encode stops: {error}")))?;
        let proxy = self.runtime_proxy().await?;
        let response_json: String = proxy
            .call("SetStoppedConnections", &(request_json.as_str(),))
            .await
            .map_err(|error| runtime_call_error("SetStoppedConnections", error))?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode SetStoppedConnections response: {error}"))
        })
    }

    async fn restore_runtime(&self, receipt: &str) -> Result<RuntimeStatus, DaemonError> {
        let proxy = self.runtime_proxy().await?;
        let response_json: String = proxy
            .call("RestoreRuntime", &(receipt,))
            .await
            .map_err(|error| runtime_call_error("RestoreRuntime", error))?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode RestoreRuntime response: {error}"))
        })
    }

    async fn apply(&self, plan: &KernelPlan) -> Result<ApplyResponse, DaemonError> {
        let plan_json = serde_json::to_string(plan)
            .map_err(|error| DaemonError::helper(format!("encode kernel plan: {error}")))?;
        let proxy = self.proxy().await?;
        let response_json: String = proxy
            .call("ApplyPlan", &(plan_json.as_str(),))
            .await
            .map_err(|error| helper_call_error("ApplyPlan", error))?;
        serde_json::from_str(&response_json)
            .map_err(|error| DaemonError::helper(format!("decode ApplyPlan response: {error}")))
    }

    async fn restore(
        &self,
        failed_candidate: &KernelPlan,
        previous: Option<&KernelPlan>,
    ) -> Result<RestoreResponse, DaemonError> {
        let failed_candidate_json = serde_json::to_string(failed_candidate)
            .map_err(|error| DaemonError::helper(format!("encode failed candidate: {error}")))?;
        let previous_json = previous
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| DaemonError::helper(format!("encode previous plan: {error}")))?;
        let previous_json = previous_json.as_deref().unwrap_or("");
        let proxy = self.proxy().await?;
        let response_json: String = proxy
            .call(
                "RestorePlan",
                &(failed_candidate_json.as_str(), previous_json),
            )
            .await
            .map_err(|error| helper_call_error("RestorePlan", error))?;
        serde_json::from_str(&response_json)
            .map_err(|error| DaemonError::helper(format!("decode RestorePlan response: {error}")))
    }

    async fn inspect(&self) -> Result<InspectResponse, DaemonError> {
        let proxy = self.proxy().await?;
        let response_json: String = proxy
            .call("Inspect", &())
            .await
            .map_err(|error| helper_call_error("Inspect", error))?;
        serde_json::from_str(&response_json)
            .map_err(|error| DaemonError::helper(format!("decode Inspect response: {error}")))
    }

    async fn cleanup(&self) -> Result<CleanupResponse, DaemonError> {
        let proxy = self.proxy().await?;
        let response_json: String = proxy
            .call("Cleanup", &())
            .await
            .map_err(|error| helper_call_error("Cleanup", error))?;
        serde_json::from_str(&response_json)
            .map_err(|error| DaemonError::helper(format!("decode Cleanup response: {error}")))
    }

    async fn recover_orphaned_resources(&self) -> Result<OrphanRecoveryResponse, DaemonError> {
        let proxy = self.proxy().await?;
        let response_json: String = proxy
            .call("RecoverOrphanedResources", &())
            .await
            .map_err(|error| helper_call_error("RecoverOrphanedResources", error))?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode RecoverOrphanedResources response: {error}"))
        })
    }

    async fn prepare_application_cgroup(&self, rule_id: &RuleId) -> Result<PathBuf, DaemonError> {
        let proxy = self.proxy().await?;
        let response_json: String = proxy
            .call("PrepareApplicationCgroup", &(rule_id.as_str(),))
            .await
            .map_err(|error| helper_call_error("PrepareApplicationCgroup", error))?;
        serde_json::from_str(&response_json).map_err(|error| {
            DaemonError::helper(format!("decode PrepareApplicationCgroup response: {error}"))
        })
    }

    async fn adopt_application_process(
        &self,
        rule_id: &RuleId,
        process: &RunningProcess,
    ) -> Result<(), DaemonError> {
        let proxy = self.proxy().await?;
        let _: String = proxy
            .call(
                "AdoptApplicationProcess",
                &(
                    rule_id.as_str(),
                    process.pid,
                    process.start_time,
                    process.executable_path.to_string_lossy().as_ref(),
                ),
            )
            .await
            .map_err(|error| helper_call_error("AdoptApplicationProcess", error))?;
        Ok(())
    }
}

/// `StreamExt::next` without a new dependency (zbus re-exports the trait).
async fn next_item<S>(stream: &mut S) -> Option<S::Item>
where
    S: zbus::export::futures_core::Stream + Unpin,
{
    std::future::poll_fn(|context| std::pin::Pin::new(&mut *stream).poll_next(context)).await
}

/// A runtime status pairs with a plan only when a granted runtime reports
/// exactly the plan's mode, and a status without a grant reports none.
fn runtime_mode_pairs(runtime: &RuntimeStatus, plan: &KernelPlan) -> bool {
    runtime.unmatched_traffic == runtime.grant.as_ref().map(|_| plan.unmatched_traffic)
}

/// An older helper without Helper2 is an incompatible peer, not a transient
/// failure: say what to do.
fn runtime_call_error(operation: &str, error: zbus::Error) -> DaemonError {
    let unknown = match &error {
        zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.UnknownMethod"
                | "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownObject"
        ),
        zbus::Error::FDO(error) => matches!(
            error.as_ref(),
            zbus::fdo::Error::UnknownMethod(_)
                | zbus::fdo::Error::UnknownInterface(_)
                | zbus::fdo::Error::UnknownObject(_)
        ),
        _ => false,
    };
    if unknown {
        DaemonError::protocol_mismatch()
    } else {
        helper_call_error(operation, error)
    }
}

/// The helper hides the rules of a policy that another user armed.
fn belongs_to_another_user(runtime: &RuntimeStatus, uid: u32) -> bool {
    uid != 0
        && runtime
            .grant
            .as_ref()
            .is_some_and(|grant| grant.owner_uid != uid)
}

fn helper_call_error(operation: &str, error: zbus::Error) -> DaemonError {
    let authorization_denied = match &error {
        zbus::Error::MethodError(name, _, _) => {
            name.as_str() == "org.freedesktop.DBus.Error.AccessDenied"
        }
        zbus::Error::FDO(error) => {
            matches!(error.as_ref(), zbus::fdo::Error::AccessDenied(_))
        }
        _ => false,
    };
    let message = format!("helper {operation} call: {error}");
    if authorization_denied {
        DaemonError::authorization(message)
    } else {
        DaemonError::helper(message)
    }
}

#[derive(Debug, Clone)]
pub struct AtomicJsonConfigRepository {
    path: PathBuf,
}

impl AtomicJsonConfigRepository {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn from_environment() -> Result<Self, DaemonError> {
        let base = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(path) => PathBuf::from(path),
            None => {
                let home = std::env::var_os("HOME").ok_or_else(|| {
                    DaemonError::config("neither XDG_CONFIG_HOME nor HOME is set")
                })?;
                PathBuf::from(home).join(".config")
            }
        };
        Ok(Self::new(base.join("routelane/desired-profile.json")))
    }
}

impl ConfigRepository for AtomicJsonConfigRepository {
    fn saved_lanes(&self) -> Vec<Lane> {
        self.path
            .parent()
            .and_then(|parent| crate::config::load_config_file(&parent.join("config.json")).ok())
            .map(|document| {
                document
                    .profiles
                    .into_iter()
                    .flat_map(|profile| profile.lanes)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn language(&self) -> Language {
        // desired-profile.json holds routing intent only. The adjacent UI config
        // document owns the session language; reading it must never save/migrate it.
        self.path
            .parent()
            .and_then(|parent| crate::config::load_config_file(&parent.join("config.json")).ok())
            .map(|document| document.language)
            .unwrap_or_default()
    }

    fn load(&self) -> Result<Option<Profile>, DaemonError> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&self.path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(DaemonError::config(format!(
                    "open {}: {error}",
                    self.path.display()
                )));
            }
        };
        let metadata = file
            .metadata()
            .map_err(|error| DaemonError::config(format!("inspect config file: {error}")))?;
        validate_owned_private_file(&metadata)?;
        if metadata.len() > MAX_CONFIG_BYTES {
            return Err(DaemonError::config("desired profile file is too large"));
        }
        let mut json = Vec::with_capacity(metadata.len() as usize);
        file.take(MAX_CONFIG_BYTES + 1)
            .read_to_end(&mut json)
            .map_err(|error| DaemonError::config(format!("read desired profile: {error}")))?;
        if json.len() as u64 > MAX_CONFIG_BYTES {
            return Err(DaemonError::config("desired profile file is too large"));
        }
        let mut desired = crate::config::decode_desired_profile(&json)
            .map_err(|error| DaemonError::config(format!("decode desired profile: {error}")))?;
        if let Some(profile) = &mut desired {
            normalize_lane_names(profile);
            validate_profile(profile).map_err(|error| {
                DaemonError::config(format!("validate desired profile: {error:?}"))
            })?;
        }
        Ok(desired)
    }

    fn save(&self, desired: Option<&Profile>) -> Result<(), DaemonError> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| DaemonError::config("desired profile path has no parent"))?;
        ensure_owned_private_directory(parent)?;
        validate_existing_destination(&self.path)?;
        let json = crate::config::encode_desired_profile(desired)
            .map_err(|error| DaemonError::config(format!("encode desired profile: {error}")))?;
        if json.len() as u64 > MAX_CONFIG_BYTES {
            return Err(DaemonError::config("desired profile is too large"));
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| DaemonError::config(format!("read system clock: {error}")))?
            .as_nanos();
        let temporary = parent.join(format!(
            ".desired-profile.{}.{nonce}.tmp",
            std::process::id()
        ));
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)
                .map_err(|error| DaemonError::config(format!("create temp config: {error}")))?;
            file.write_all(&json)
                .map_err(|error| DaemonError::config(format!("write temp config: {error}")))?;
            file.sync_all()
                .map_err(|error| DaemonError::config(format!("sync temp config: {error}")))?;
            fs::rename(&temporary, &self.path).map_err(|error| {
                DaemonError::config(format!("replace desired profile: {error}"))
            })?;
            File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(|error| DaemonError::config(format!("sync config directory: {error}")))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

fn ensure_owned_private_directory(path: &Path) -> Result<(), DaemonError> {
    fs::create_dir_all(path)
        .map_err(|error| DaemonError::config(format!("create config directory: {error}")))?;
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| DaemonError::config(format!("inspect config directory: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() || metadata.uid() != effective_uid()
    {
        return Err(DaemonError::config(
            "config directory must be a real directory owned by the daemon user",
        ));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| DaemonError::config(format!("secure config directory: {error}")))
}

fn validate_existing_destination(path: &Path) -> Result<(), DaemonError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => validate_owned_private_file(&metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(DaemonError::config(format!(
            "inspect existing desired profile: {error}"
        ))),
    }
}

fn validate_owned_private_file(metadata: &fs::Metadata) -> Result<(), DaemonError> {
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.uid() != effective_uid()
        || metadata.mode() & 0o077 != 0
    {
        return Err(DaemonError::config(
            "desired profile must be a user-owned, non-symlink 0600 file",
        ));
    }
    Ok(())
}

fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and does not dereference pointers.
    unsafe { libc::geteuid() }
}
