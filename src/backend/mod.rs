mod address_extension;
mod cgroup;
mod destination;
mod inspect;
mod interface_settings;
mod legacy_journal;
mod legacy_journal_v2;
mod legacy_nft_v2;
mod nft_document;
mod nftables;
mod plan;
mod planner;
mod policy_route;
mod primary;
mod privileged;
mod routing_preview;
mod rule_dns;
mod runtime;
mod runtime_monitor;
mod topology;
mod transaction;

pub(crate) use address_extension::is_public_address;
pub use address_extension::{AddressExtension, AddressExtensionResponse, MAX_EXTENSION_JSON_BYTES};
pub use cgroup::{
    application_cgroup_rule_ids, ApplicationCgroupManager, CgroupError, ProcessIdentity,
};
pub(crate) use destination::destination_exit;
pub use destination::DestinationExit;
pub use inspect::{
    build_snapshot_commands, detect_resource_conflicts, detect_resource_conflicts_for_update,
    KernelSnapshot, ResourceConflict, ResourceState, SnapshotCommands, SnapshotInput,
    SnapshotParseError, SnapshotSource,
};
pub use interface_settings::{
    InterfaceSettingReceipt, MarkAwareRpf, MarkAwareRpfBackend, SystemMarkAwareRpfBackend,
};
pub use nft_document::{
    render_activated_nft_document, render_nft_document, render_restore_guard_document,
};
pub use nftables::{render_ruleset, NftRenderError, TableMode};
pub use plan::{
    CompiledAction, CompiledRule, CompiledTarget, KernelPlan, LaneAvailability, LanePlan, PlanHash,
    ResolutionSnapshot, RouteMode, StoppedConnection, MARK_BASE, MARK_MAX, RULE_PRIORITY_BASE,
    RULE_PRIORITY_MAX, TABLE_BASE, TABLE_MAX,
};
pub(crate) use planner::check_application_blocks;
pub use planner::{compile_profile, compile_profile_with_primary, Capability, PlanError};
pub use policy_route::{
    build_policy_commands, install_steps, lane_unicast_route, retire_steps, transition_steps,
    CommandSpec, IpFamily, OwnedRoute, Program, RoutingPlan, RoutingStep, TERMINAL_ROUTE_METRIC,
};
pub use primary::{FamilyExit, FamilyPair, PrimaryDecision, PrimarySelector};
pub use privileged::{
    validate_privileged_plan, ApplyResponse, AuthorizationError, Authorizer, CleanupResponse,
    InspectResponse, OrphanRecoveryResponse, PrivilegedBackend, PrivilegedError, PrivilegedService,
    RestoreResponse, ServiceError, SystemPolkitAuthorizer, SystemPrivilegedBackend,
    ValidationError, MAX_PLAN_JSON_BYTES,
};
#[cfg(feature = "root-integration")]
pub use privileged::{CommandPrivilegedBackend, FileAppliedStateStore, ProcessCommandExecutor};
pub use routing_preview::{routing_preview, RoutingPreview, RoutingWarning};
pub(crate) use rule_dns::rule_connection;
pub use rule_dns::{RuleDnsStatus, UncoveredReason, UncoveredSite};
pub use runtime::{
    policy_hash, restrict_to_grant, RuntimeActivation, RuntimeApplyResponse, RuntimeEnvironment,
    RuntimeGrant, RuntimePhase, RuntimeRecord, RuntimeRestoreReceipt, RuntimeStatus, StopRequest,
    SystemRuntimeEnvironment, MAX_ACTIVATION_JSON_BYTES, MAX_STOP_JSON_BYTES,
    RUNTIME_PROTOCOL_VERSION,
};
pub use runtime_monitor::{
    drive_runtime, forward_kernel_notifications, MonitorEvent, MonitorTiming, RuntimeRefresher,
};
pub use topology::{
    capture_system_topology, parse_topology, InterfaceIdentity, InterfaceTopology, TopologyError,
    TopologyInput, TopologySnapshot,
};
pub use transaction::{
    apply_plan, AppliedKernelState, ApplyError, ApplyStage, KernelRunner, MutationFailure,
    RunnerError,
};
