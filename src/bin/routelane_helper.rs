use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use routelane::backend::{
    application_cgroup_rule_ids, capture_system_topology, drive_runtime,
    forward_kernel_notifications, validate_privileged_plan, ApplicationCgroupManager, KernelPlan,
    MonitorEvent, MonitorTiming, PrivilegedService, ProcessIdentity, RuntimePhase,
    RuntimeRefresher, RuntimeStatus, ServiceError, SystemPolkitAuthorizer, SystemPrivilegedBackend,
    TopologySnapshot, MAX_PLAN_JSON_BYTES, RUNTIME_PROTOCOL_VERSION,
};
use routelane::domain::RuleId;
use serde::Serialize;
use zbus::object_server::SignalEmitter;

#[cfg(feature = "root-integration")]
use std::future::{ready, Ready};
#[cfg(feature = "root-integration")]
use std::io::{BufRead, Write};

#[cfg(feature = "root-integration")]
use routelane::backend::{
    AuthorizationError, Authorizer, CommandPrivilegedBackend, FileAppliedStateStore,
    ProcessCommandExecutor,
};
#[cfg(feature = "root-integration")]
use serde::Deserialize;

const BUS_NAME: &str = "io.github.routelane.Helper";
const OBJECT_PATH: &str = "/io/github/routelane/Helper";

type HelperCore = PrivilegedService<SystemPolkitAuthorizer, SystemPrivilegedBackend>;

struct DbusHelper {
    core: Arc<HelperCore>,
    authorizer: SystemPolkitAuthorizer,
    cgroups: ApplicationCgroupManager,
}

/// Runtime authority interface. Activation and restore are authorized per
/// call; automatic refresh has no method here at all. `extend_addresses` asks
/// nothing: the authorized profile has to allow it. The same holds for
/// `set_stopped_connections`.
struct DbusHelper2 {
    core: Arc<HelperCore>,
    authorizer: SystemPolkitAuthorizer,
    cgroups: ApplicationCgroupManager,
    started: Instant,
    /// Wakes the runtime monitor when a failure needs its recovery.
    monitor: tokio::sync::mpsc::Sender<MonitorEvent>,
}

#[zbus::interface(name = "io.github.routelane.Helper2")]
impl DbusHelper2 {
    /// Read-only capability query: the daemon checks it before it saves a
    /// desired profile or asks for any mutation. Needs no authorization.
    async fn get_runtime_protocol(&self) -> u32 {
        RUNTIME_PROTOCOL_VERSION
    }

    async fn activate_runtime(
        &self,
        activation_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        self.activate(activation_json, None, header, emitter).await
    }

    async fn activate_previewed(
        &self,
        activation_json: &str,
        preview_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        self.activate(activation_json, Some(preview_json), header, emitter)
            .await
    }

    async fn extend_addresses(
        &self,
        extension_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        let uid = self
            .caller_uid(header.sender().map(|sender| sender.as_str()))
            .await?;
        let caller = self.core.caller_turn(uid).await;
        let result = self
            .core
            .extend_addresses(extension_json, &caller, self.observation())
            .await;
        match result {
            Ok(response) => {
                if !response.added.is_empty() {
                    announce(&emitter, &response.status).await;
                }
                serialize_response(&response)
            }
            Err(error) => Err(self.failed_adjustment(error)),
        }
    }

    async fn set_stopped_connections(
        &self,
        request_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        let uid = self
            .caller_uid(header.sender().map(|sender| sender.as_str()))
            .await?;
        let caller = self.core.caller_turn(uid).await;
        let (status, changed) = self
            .core
            .set_stopped_connections(request_json, &caller, self.observation())
            .await
            .map_err(|error| self.failed_adjustment(error))?;
        if changed {
            announce(&emitter, &status).await;
        }
        serialize_response(&status)
    }

    async fn restore_runtime(
        &self,
        receipt: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        let uid = self.caller_uid(sender).await?;
        let status = self
            .core
            .restore_runtime(sender, receipt.to_owned(), uid)
            .await
            .map_err(to_fdo_error)?;
        announce(&emitter, &status).await;
        serialize_response(&status)
    }

    async fn inspect(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        let uid = resolve_caller_uid(&self.authorizer, sender).await?;
        inspect_with_observed_networks(&self.core, uid).await
    }

    async fn cleanup(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        let response = self
            .core
            .cleanup(header.sender().map(|sender| sender.as_str()))
            .await
            .map_err(to_fdo_error)?;
        if let Ok(status) = self.core.runtime_status().await {
            announce(&emitter, &status).await;
        }
        serialize_response(&response)
    }

    #[zbus(signal)]
    async fn runtime_changed(emitter: &SignalEmitter<'_>, status_json: &str) -> zbus::Result<()>;
}

impl DbusHelper2 {
    async fn activate(
        &self,
        activation_json: &str,
        preview_json: Option<&str>,
        header: zbus::message::Header<'_>,
        emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        let uid = self.caller_uid(sender).await?;
        let cgroups = self.cgroups.clone();
        let started = self.started;
        let response = self
            .core
            .activate_runtime(
                sender,
                activation_json,
                uid,
                preview_json,
                move || {
                    capture_system_topology()
                        .map(|snapshot| (snapshot, started.elapsed()))
                        .map_err(|error| error.to_string())
                },
                move |rules| prepare_application_cgroups(&cgroups, rules, uid),
            )
            .await
            .map_err(to_fdo_error)?;
        announce(&emitter, &response.status).await;
        serialize_response(&response)
    }

    /// What a change without an authorization is checked against.
    fn observation(
        &self,
    ) -> impl FnOnce() -> Result<(TopologySnapshot, std::time::Duration), String> + Send + 'static
    {
        let started = self.started;
        move || {
            capture_system_topology()
                .map(|snapshot| (snapshot, started.elapsed()))
                .map_err(|error| error.to_string())
        }
    }

    fn failed_adjustment(&self, error: ServiceError) -> zbus::fdo::Error {
        // A refused caller or request changed nothing to recover from. A full
        // channel already holds a wake-up.
        if matches!(error, ServiceError::Backend(_)) {
            let _ = self.monitor.try_send(MonitorEvent::Changed);
        }
        to_fdo_error(error)
    }

    async fn caller_uid(&self, sender: Option<&str>) -> zbus::fdo::Result<u32> {
        resolve_caller_uid(&self.authorizer, sender).await
    }
}

async fn resolve_caller_uid(
    authorizer: &SystemPolkitAuthorizer,
    sender: Option<&str>,
) -> zbus::fdo::Result<u32> {
    let sender =
        sender.ok_or_else(|| zbus::fdo::Error::AccessDenied("missing sender".to_owned()))?;
    authorizer
        .caller_uid(sender)
        .await
        .map_err(|error| zbus::fdo::Error::AccessDenied(error.to_string()))
}

async fn announce(emitter: &SignalEmitter<'_>, status: &RuntimeStatus) {
    if let Ok(json) = serde_json::to_string(&status.announcement()) {
        if let Err(error) = DbusHelper2::runtime_changed(emitter, &json).await {
            eprintln!("routelane-helper could not announce runtime status: {error}");
        }
    }
}

/// Read-only Inspect plus the directly connected networks from a fresh root
/// topology capture (off the async worker). A failed or unobserved capture
/// leaves them `None`, so a preview can never present unknown facts as safe.
async fn inspect_with_observed_networks(core: &HelperCore, uid: u32) -> zbus::fdo::Result<String> {
    // Held across the topology capture, which is as costly as the inspection.
    let caller = core.caller_turn(uid).await;
    let mut response = core.inspect(&caller).await.map_err(to_fdo_error)?;
    match capture_topology().await {
        Ok(topology) if topology.is_observed() => {
            response.observed_connected_networks = Some(topology.connected_networks());
        }
        Ok(_) => response
            .diagnostics
            .push("HELPER_TOPOLOGY_UNAVAILABLE: connected networks were not observed".into()),
        Err(error) => response
            .diagnostics
            .push(format!("HELPER_TOPOLOGY_UNAVAILABLE: {error}")),
    }
    serialize_response(&response)
}

async fn capture_topology() -> Result<TopologySnapshot, String> {
    tokio::task::spawn_blocking(capture_system_topology)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

/// Application cgroups must exist before nftables can match them.
fn prepare_application_cgroups(
    cgroups: &ApplicationCgroupManager,
    rules: &[RuleId],
    uid: u32,
) -> Result<(), ServiceError> {
    for id in rules {
        cgroups
            .prepare(id, uid)
            .map_err(|error| ServiceError::Backend(error.to_string()))?;
    }
    Ok(())
}

/// Kernel-event refresh glue. It holds no authorizer.
struct HelperRefresher {
    core: Arc<HelperCore>,
    connection: zbus::Connection,
    started: Instant,
    last: Mutex<Option<RuntimeStatus>>,
}

impl HelperRefresher {
    async fn publish(&self, status: &RuntimeStatus) {
        let changed = {
            let mut last = self.last.lock().unwrap();
            let changed = last.as_ref() != Some(status);
            *last = Some(status.clone());
            changed
        };
        if !changed {
            return;
        }
        if let Ok(iface) = self
            .connection
            .object_server()
            .interface::<_, DbusHelper2>(OBJECT_PATH)
            .await
        {
            announce(iface.signal_emitter(), status).await;
        }
    }
}

impl RuntimeRefresher for HelperRefresher {
    fn refresh(&self) -> Pin<Box<dyn Future<Output = Option<RuntimeStatus>> + Send + '_>> {
        Box::pin(async move {
            let status = self.core.runtime_status().await.ok()?;
            if status.phase == RuntimePhase::Inactive {
                self.publish(&status).await;
                return Some(status);
            }
            let status = match capture_topology().await {
                Ok(topology) => self
                    .core
                    .refresh_runtime(topology, self.started.elapsed())
                    .await
                    .ok()?,
                Err(error) => self.core.degrade_runtime(error).await.ok()?,
            };
            self.publish(&status).await;
            Some(status)
        })
    }

    fn degrade(&self, reason: String) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if let Ok(status) = self.core.degrade_runtime(reason).await {
                self.publish(&status).await;
            }
        })
    }
}

/// Subscribes to kernel notifications before the initial snapshot, which also
/// resumes a journaled runtime after a helper restart.
async fn run_runtime_monitor(
    refresher: Arc<HelperRefresher>,
    sender: tokio::sync::mpsc::Sender<MonitorEvent>,
    receiver: tokio::sync::mpsc::Receiver<MonitorEvent>,
) {
    let start_forwarder = move || {
        tokio::spawn(forward_kernel_notifications(sender.clone()));
    };
    start_forwarder();
    drive_runtime(
        &*refresher,
        receiver,
        MonitorTiming::default(),
        start_forwarder,
    )
    .await;
}

#[zbus::interface(name = "io.github.routelane.Helper1")]
impl DbusHelper {
    async fn apply_plan(
        &self,
        plan_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        self.core
            .authorize_mutation(sender)
            .await
            .map_err(to_fdo_error)?;
        if plan_json.len() > MAX_PLAN_JSON_BYTES {
            return Err(zbus::fdo::Error::InvalidArgs(
                "kernel plan exceeds the maximum size".to_owned(),
            ));
        }
        let plan: KernelPlan = serde_json::from_str(plan_json)
            .map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        validate_privileged_plan(&plan)
            .map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        let sender =
            sender.ok_or_else(|| zbus::fdo::Error::AccessDenied("missing sender".to_owned()))?;
        let uid = self
            .authorizer
            .caller_uid(sender)
            .await
            .map_err(|error| zbus::fdo::Error::AccessDenied(error.to_string()))?;
        for rule_id in application_cgroup_rule_ids(&plan.rules)
            .map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?
        {
            self.cgroups
                .prepare(&rule_id, uid)
                .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        }
        let response = self
            .core
            .apply_plan(Some(sender), plan_json)
            .await
            .map_err(to_fdo_error)?;
        serialize_response(&response)
    }

    async fn inspect(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        let uid = resolve_caller_uid(&self.authorizer, sender).await?;
        inspect_with_observed_networks(&self.core, uid).await
    }

    async fn restore_plan(
        &self,
        failed_candidate_json: &str,
        previous_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let response = self
            .core
            .restore_plan(
                header.sender().map(|sender| sender.as_str()),
                failed_candidate_json,
                (!previous_json.is_empty()).then_some(previous_json),
            )
            .await
            .map_err(to_fdo_error)?;
        serialize_response(&response)
    }

    async fn cleanup(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let response = self
            .core
            .cleanup(header.sender().map(|sender| sender.as_str()))
            .await
            .map_err(to_fdo_error)?;
        serialize_response(&response)
    }

    async fn recover_orphaned_resources(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        self.core
            .authorize_mutation(sender)
            .await
            .map_err(to_fdo_error)?;
        let cgroups = self
            .cgroups
            .verified_orphan_directories()
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        let response = self
            .core
            .recover_orphaned_resources(sender)
            .await
            .map_err(to_fdo_error)?;
        self.cgroups
            .remove_verified_orphan_directories(&cgroups)
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        serialize_response(&response)
    }

    async fn prepare_application_cgroup(
        &self,
        rule_id: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        self.core
            .authorize_mutation(sender)
            .await
            .map_err(to_fdo_error)?;
        let sender =
            sender.ok_or_else(|| zbus::fdo::Error::AccessDenied("missing sender".into()))?;
        let uid = self
            .authorizer
            .caller_uid(sender)
            .await
            .map_err(|error| zbus::fdo::Error::AccessDenied(error.to_string()))?;
        let path = self
            .cgroups
            .prepare(&routelane::domain::RuleId::from(rule_id), uid)
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        serialize_response(&path)
    }

    async fn adopt_application_process(
        &self,
        rule_id: &str,
        pid: u32,
        start_time: u64,
        executable_path: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<String> {
        let sender = header.sender().map(|sender| sender.as_str());
        self.core
            .authorize_mutation(sender)
            .await
            .map_err(to_fdo_error)?;
        let uid = resolve_caller_uid(&self.authorizer, sender).await?;
        self.cgroups
            .adopt(
                &routelane::domain::RuleId::from(rule_id),
                &ProcessIdentity::new(pid, start_time, executable_path.into()),
                uid,
            )
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        serialize_response(&serde_json::json!({"adopted": true}))
    }
}

fn serialize_response(response: &impl Serialize) -> zbus::fdo::Result<String> {
    serde_json::to_string(response).map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
}

fn to_fdo_error(error: ServiceError) -> zbus::fdo::Error {
    match error {
        ServiceError::MissingSender | ServiceError::Authorization(_) => {
            zbus::fdo::Error::AccessDenied(error.to_string())
        }
        ServiceError::PlanTooLarge { .. }
        | ServiceError::InvalidPlanJson(_)
        | ServiceError::Validation(_) => zbus::fdo::Error::InvalidArgs(error.to_string()),
        ServiceError::Backend(_) | ServiceError::StatePoisoned => {
            zbus::fdo::Error::Failed(error.to_string())
        }
    }
}

#[tokio::main]
async fn main() {
    if unsafe { libc::getuid() } != 0 {
        eprintln!("routelane-helper must run as root");
        std::process::exit(1);
    }
    #[cfg(feature = "root-integration")]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--root-integration-stdio"))
        && std::env::args_os().len() == 2
    {
        if let Err(error) = run_root_integration_stdio().await {
            eprintln!("routelane-helper root integration transport failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args_os().len() != 1 {
        eprintln!("usage: routelane-helper");
        std::process::exit(2);
    }
    if let Err(error) = run_dbus_service().await {
        eprintln!("routelane-helper D-Bus service failed: {error}");
        std::process::exit(1);
    }
}

async fn run_dbus_service() -> zbus::Result<()> {
    let connection = zbus::Connection::system().await?;
    let authorizer = SystemPolkitAuthorizer::new(connection.clone());
    let started = Instant::now();
    let core = Arc::new(PrivilegedService::new(
        authorizer.clone(),
        SystemPrivilegedBackend::default(),
    ));
    let helper = DbusHelper {
        core: Arc::clone(&core),
        authorizer: authorizer.clone(),
        cgroups: ApplicationCgroupManager::system(),
    };
    let (monitor, events) = tokio::sync::mpsc::channel(1);
    let helper2 = DbusHelper2 {
        core: Arc::clone(&core),
        authorizer,
        cgroups: ApplicationCgroupManager::system(),
        started,
        monitor: monitor.clone(),
    };
    connection.object_server().at(OBJECT_PATH, helper).await?;
    connection.object_server().at(OBJECT_PATH, helper2).await?;
    connection.request_name(BUS_NAME).await?;
    let refresher = HelperRefresher {
        core,
        connection: connection.clone(),
        started,
        last: Mutex::new(None),
    };
    tokio::spawn(run_runtime_monitor(Arc::new(refresher), monitor, events));
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(feature = "root-integration")]
#[derive(Debug, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
enum RootIntegrationRequest {
    Apply {
        plan_json: String,
    },
    Inspect,
    Restore {
        failed_candidate_json: String,
        previous_json: Option<String>,
    },
    Cleanup,
    RecoverOrphanedResources,
    SetFailPoint {
        value: Option<String>,
        /// Test-only: the activate_nft fail point waits while this file exists.
        #[serde(default)]
        pause_file: Option<String>,
        /// Test-only: a rollback waits while this file exists, at the point
        /// where no RouteLane policy rule or route remains.
        #[serde(default)]
        restore_pause_file: Option<String>,
    },
    /// Test-only: runtime activation with an explicit caller and clock.
    ActivateRuntime {
        activation_json: String,
        uid: u32,
        now_ms: u64,
    },
    /// Test-only stand-in for a kernel notification; production has no
    /// callable refresh.
    RefreshRuntime {
        now_ms: u64,
    },
    RestoreRuntime {
        receipt: String,
        uid: u32,
    },
    /// Test-only: an address extension with an explicit caller and clock.
    ExtendAddresses {
        extension_json: String,
        uid: u32,
        now_ms: u64,
    },
    SetStoppedConnections {
        request_json: String,
        uid: u32,
        now_ms: u64,
    },
    Exit,
}

#[cfg(feature = "root-integration")]
struct RootIntegrationAuthorizer;

#[cfg(feature = "root-integration")]
impl Authorizer for RootIntegrationAuthorizer {
    type Future<'a> = Ready<Result<(), AuthorizationError>>;

    fn authorize<'a>(&'a self, _sender: &'a str) -> Self::Future<'a> {
        ready(Ok(()))
    }
}

#[cfg(feature = "root-integration")]
async fn run_root_integration_stdio() -> Result<(), Box<dyn std::error::Error>> {
    const TEST_SENDER: &str = ":routelane-root-integration";
    let state_directory = std::env::var_os("ROUTELANE_TEST_STATE_DIRECTORY")
        .ok_or("ROUTELANE_TEST_STATE_DIRECTORY is required")?;
    let store = FileAppliedStateStore::isolated_root_integration(std::path::PathBuf::from(
        state_directory,
    ))?;
    let service = PrivilegedService::new(
        RootIntegrationAuthorizer,
        CommandPrivilegedBackend::with_store(ProcessCommandExecutor, store)
            .with_interface_settings(routelane::backend::SystemMarkAwareRpfBackend)
            .with_runtime_environment(routelane::backend::SystemRuntimeEnvironment),
    );
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();

    for line in stdin.lock().lines() {
        let response = match serde_json::from_str::<RootIntegrationRequest>(&line?) {
            Ok(RootIntegrationRequest::Apply { plan_json }) => service
                .apply_plan(Some(TEST_SENDER), &plan_json)
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::Inspect) => service
                .inspect(&service.caller_turn(0).await)
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::Restore {
                failed_candidate_json,
                previous_json,
            }) => service
                .restore_plan(
                    Some(TEST_SENDER),
                    &failed_candidate_json,
                    previous_json.as_deref(),
                )
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::Cleanup) => service
                .cleanup(Some(TEST_SENDER))
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::RecoverOrphanedResources) => service
                .recover_orphaned_resources(Some(TEST_SENDER))
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::SetFailPoint {
                value,
                pause_file,
                restore_pause_file,
            }) => {
                if value
                    .as_deref()
                    .is_some_and(|value| value != "activate_nft")
                {
                    serde_json::json!({"error": "unsupported root integration fail point"})
                } else {
                    match value.as_deref() {
                        Some(value) => std::env::set_var("ROUTELANE_TEST_FAIL_POINT", value),
                        None => std::env::remove_var("ROUTELANE_TEST_FAIL_POINT"),
                    }
                    match pause_file.as_deref() {
                        Some(path) => std::env::set_var("ROUTELANE_TEST_FAIL_PAUSE", path),
                        None => std::env::remove_var("ROUTELANE_TEST_FAIL_PAUSE"),
                    }
                    match restore_pause_file.as_deref() {
                        Some(path) => std::env::set_var("ROUTELANE_TEST_RESTORE_PAUSE", path),
                        None => std::env::remove_var("ROUTELANE_TEST_RESTORE_PAUSE"),
                    }
                    serde_json::json!({"ok": {"fail_point": value}})
                }
            }
            Ok(RootIntegrationRequest::ActivateRuntime {
                activation_json,
                uid,
                now_ms,
            }) => service
                .activate_runtime(
                    Some(TEST_SENDER),
                    &activation_json,
                    uid,
                    None,
                    move || {
                        capture_system_topology()
                            .map(|snapshot| (snapshot, std::time::Duration::from_millis(now_ms)))
                            .map_err(|error| error.to_string())
                    },
                    |_| Ok(()),
                )
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::RefreshRuntime { now_ms }) => match capture_topology().await
            {
                Ok(topology) => service
                    .refresh_runtime(topology, std::time::Duration::from_millis(now_ms))
                    .await
                    .map(|response| serde_json::json!({"ok": response}))
                    .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
                Err(error) => serde_json::json!({"error": error}),
            },
            Ok(RootIntegrationRequest::RestoreRuntime { receipt, uid }) => service
                .restore_runtime(Some(TEST_SENDER), receipt, uid)
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::ExtendAddresses {
                extension_json,
                uid,
                now_ms,
            }) => service
                .extend_addresses(
                    &extension_json,
                    &service.caller_turn(uid).await,
                    move || {
                        capture_system_topology()
                            .map(|snapshot| (snapshot, std::time::Duration::from_millis(now_ms)))
                            .map_err(|error| error.to_string())
                    },
                )
                .await
                .map(|response| serde_json::json!({"ok": response}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::SetStoppedConnections {
                request_json,
                uid,
                now_ms,
            }) => service
                .set_stopped_connections(
                    &request_json,
                    &service.caller_turn(uid).await,
                    move || {
                        capture_system_topology()
                            .map(|snapshot| (snapshot, std::time::Duration::from_millis(now_ms)))
                            .map_err(|error| error.to_string())
                    },
                )
                .await
                .map(|(status, _)| serde_json::json!({"ok": status}))
                .unwrap_or_else(|error| serde_json::json!({"error": error.to_string()})),
            Ok(RootIntegrationRequest::Exit) => break,
            Err(error) => serde_json::json!({"error": format!("invalid request: {error}")}),
        };
        serde_json::to_writer(&mut stdout, &response)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    std::env::remove_var("ROUTELANE_TEST_FAIL_POINT");
    std::env::remove_var("ROUTELANE_TEST_FAIL_PAUSE");
    std::env::remove_var("ROUTELANE_TEST_RESTORE_PAUSE");
    Ok(())
}
