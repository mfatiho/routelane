//! Daemon IPC v5: the helper owns runtime authority, generations and the
//! applied routing mode; the daemon only verifies, pairs and reports them.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use routelane::backend::{
    compile_profile, policy_hash, AddressExtension, AddressExtensionResponse, CleanupResponse,
    CompiledTarget, DestinationExit, FamilyExit, InspectResponse, KernelPlan, KernelSnapshot,
    OrphanRecoveryResponse, ResolutionSnapshot, RestoreResponse, RuntimeActivation,
    RuntimeApplyResponse, RuntimeGrant, RuntimePhase, RuntimeStatus, SnapshotInput,
    TopologySnapshot, RUNTIME_PROTOCOL_VERSION,
};
use routelane::daemon::{
    ConfigRepository, DaemonError, DaemonService, PrivilegedHelperClient, ResolutionProvider,
    TopologyProvider,
};
use routelane::domain::{
    HealthState, Lane, LaneFailurePolicy, Profile, ProfileId, Rule, RuleAction, RuleId, RuleSource,
    RuleTarget, UnmatchedTraffic,
};
use routelane::ipc::{
    DaemonEnvelope, DaemonEvent, DaemonRequest, DaemonResult, DaemonStatus, IPC_PROTOCOL_VERSION,
};

#[derive(Clone, Default)]
struct EmptyTopology;

#[async_trait]
impl TopologyProvider for EmptyTopology {
    async fn snapshot(&self, _profile: &Profile) -> Result<TopologySnapshot, DaemonError> {
        Ok(TopologySnapshot::empty())
    }
}

#[derive(Clone, Default)]
struct NoResolutions;

#[async_trait]
impl ResolutionProvider for NoResolutions {
    async fn snapshot(&self, _profile: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
        Ok(ResolutionSnapshot::empty())
    }
}

#[derive(Default)]
struct HelperState {
    live: Option<KernelPlan>,
    runtime: RuntimeStatus,
    previous: Option<(Option<KernelPlan>, RuntimeStatus)>,
    activations: usize,
    restores: Vec<String>,
    wrong_policy: bool,
    /// Runtime protocol this helper reports; `None` is the current one.
    protocol: Option<u32>,
    protocol_queries: usize,
    cleanups: usize,
    fail_activation: bool,
    /// Reports a mode other than the one its plan was compiled with.
    wrong_mode: bool,
    /// Every status announced on the bus, in order.
    announced: Vec<RuntimeStatus>,
    /// Owned kernel resources are left without a journaled plan.
    orphaned: bool,
    /// What was activated, for an extension of the same policy.
    activation: Option<RuntimeActivation>,
    /// Addresses the daemon asked to add, in order.
    extensions: Vec<Vec<String>>,
    refuse_extension: bool,
}

/// Helper2 emulation: compiles and owns the plan, issues receipts.
#[derive(Clone, Default)]
struct RuntimeHelper(Arc<Mutex<HelperState>>);

impl RuntimeHelper {
    /// An automatic failover the helper performed on its own.
    fn transition(&self, phase: RuntimePhase) -> RuntimeStatus {
        let mut state = self.0.lock().unwrap();
        let mut plan = state.live.clone().expect("armed plan");
        plan.generation += 1;
        plan.primary.effective.v4 = FamilyExit::Blocked;
        state.runtime.generation = plan.generation;
        state.runtime.decision = Some(plan.primary.clone());
        state.runtime.phase = phase;
        state.runtime.last_error =
            (phase != RuntimePhase::Armed).then(|| "kernel monitor closed".to_owned());
        state.live = Some(plan);
        state.runtime.clone()
    }
}

#[async_trait]
impl PrivilegedHelperClient for RuntimeHelper {
    async fn runtime_protocol_version(&self) -> Result<u32, DaemonError> {
        let mut state = self.0.lock().unwrap();
        state.protocol_queries += 1;
        Ok(state.protocol.unwrap_or(RUNTIME_PROTOCOL_VERSION))
    }

    async fn apply(
        &self,
        _plan: &KernelPlan,
    ) -> Result<routelane::backend::ApplyResponse, DaemonError> {
        panic!("IPC v2 never sends a daemon-compiled plan")
    }

    async fn restore(
        &self,
        _failed: &KernelPlan,
        _previous: Option<&KernelPlan>,
    ) -> Result<RestoreResponse, DaemonError> {
        panic!("IPC v2 restores only through helper-issued receipts")
    }

    async fn activate_runtime(
        &self,
        activation: &RuntimeActivation,
    ) -> Result<RuntimeApplyResponse, DaemonError> {
        let mut state = self.0.lock().unwrap();
        state.activations += 1;
        if state.fail_activation {
            return Err(DaemonError::helper("activation failed"));
        }
        let generation = state.live.as_ref().map_or(0, |plan| plan.generation);
        if activation.expected_generation != generation {
            return Err(DaemonError::helper("stale expected generation"));
        }
        let plan = compile_profile(
            &activation.profile,
            &TopologySnapshot::empty(),
            &activation.resolutions,
            generation + 1,
        )
        .unwrap();
        let mut policy = policy_hash(&activation.profile, &activation.resolutions);
        if state.wrong_policy {
            policy = policy_hash(
                &activation.profile,
                &ResolutionSnapshot::from_rule(
                    RuleId::from("other"),
                    vec!["192.0.2.0/24".parse().unwrap()],
                ),
            );
        }
        let mut mode = activation.profile.routing.unmatched_traffic;
        if state.wrong_mode {
            mode = match mode {
                UnmatchedTraffic::PreserveSystem => UnmatchedTraffic::UsePrimary,
                UnmatchedTraffic::UsePrimary => UnmatchedTraffic::PreserveSystem,
            };
        }
        state.previous = Some((state.live.clone(), state.runtime.clone()));
        state.runtime = RuntimeStatus {
            unmatched_traffic: Some(mode),
            rule_dns: None,
            stopped: Default::default(),
            grant: Some(RuntimeGrant {
                owner_uid: 1000,
                boot_id: "boot".into(),
                network_namespace: 1,
                policy_hash: policy,
                interfaces: Default::default(),
            }),
            generation: plan.generation,
            decision: Some(plan.primary.clone()),
            phase: RuntimePhase::Armed,
            last_error: None,
            failback_in_ms: None,
        };
        state.activation = Some(activation.clone());
        state.live = Some(plan.clone());
        let armed = state.runtime.clone();
        state.announced.push(armed);
        Ok(RuntimeApplyResponse {
            status: state.runtime.clone(),
            plan,
            rollback_receipt: format!("receipt-{generation}"),
        })
    }

    async fn extend_addresses(
        &self,
        extension: &AddressExtension,
    ) -> Result<AddressExtensionResponse, DaemonError> {
        let mut state = self.0.lock().unwrap();
        let mut activation = state.activation.clone().expect("armed policy");
        let mut asked = Vec::new();
        for rule in &activation.profile.rules {
            if let Some(added) = extension.addresses.addresses(&rule.id) {
                asked.extend(added.iter().map(|a| format!("{} {a}", rule.id.as_str())));
                let mut all = activation.resolutions.addresses(&rule.id).unwrap().to_vec();
                all.extend(added);
                activation.resolutions.insert(rule.id.clone(), all);
            }
        }
        state.extensions.push(asked);
        let generation = state.live.as_ref().unwrap().generation;
        if state.refuse_extension || extension.expected_generation != generation {
            return Err(DaemonError::helper("extension refused"));
        }
        let plan = compile_profile(
            &activation.profile,
            &TopologySnapshot::empty(),
            &activation.resolutions,
            generation + 1,
        )
        .unwrap();
        // The grant still names the policy the user approved.
        state.runtime.generation = plan.generation;
        state.activation = Some(activation);
        state.live = Some(plan);
        Ok(AddressExtensionResponse {
            status: state.runtime.clone(),
            added: extension.addresses.clone(),
        })
    }

    async fn restore_runtime(&self, receipt: &str) -> Result<RuntimeStatus, DaemonError> {
        let mut state = self.0.lock().unwrap();
        state.restores.push(receipt.to_owned());
        let (mut plan, mut runtime) = state.previous.take().expect("a receipt was issued");
        // Like the real helper: a restored policy is a new generation.
        if let Some(plan) = &mut plan {
            plan.generation = state.runtime.generation + 1;
            runtime.generation = plan.generation;
        }
        state.live = plan;
        state.runtime = runtime.clone();
        state.announced.push(runtime.clone());
        Ok(runtime)
    }

    async fn inspect(&self) -> Result<InspectResponse, DaemonError> {
        let state = self.0.lock().unwrap();
        let plan = state.live.clone();
        let nft = if plan.is_some() {
            br#"{"nftables":[{"table":{"family":"inet","name":"routelane"}}]}"#.as_slice()
        } else {
            br#"{"nftables":[]}"#.as_slice()
        };
        let snapshot = KernelSnapshot::parse(SnapshotInput {
            ipv4_routes: b"[]",
            ipv6_routes: b"[]",
            ipv4_rules: b"[]",
            ipv6_rules: b"[]",
            nft,
        })
        .unwrap();
        let snapshot = match &plan {
            Some(plan) => snapshot.with_nft_ownership(plan.generation, plan.content_hash()),
            None => snapshot,
        };
        Ok(InspectResponse {
            applied_profile_hash: None,
            generation: plan.as_ref().map(|plan| plan.generation),
            plan_hash: plan.as_ref().map(KernelPlan::content_hash),
            applied_plan: plan,
            routelane_table_present: state.live.is_some() || state.orphaned,
            snapshot,
            diagnostics: vec![],
            // This fake never observes topology: no preview facts.
            observed_connected_networks: Some(vec![]),
            runtime: state.runtime.clone(),
        })
    }

    async fn cleanup(&self) -> Result<CleanupResponse, DaemonError> {
        let mut state = self.0.lock().unwrap();
        state.cleanups += 1;
        state.live = None;
        state.runtime = RuntimeStatus::default();
        state.announced.push(RuntimeStatus::default());
        Ok(CleanupResponse {
            cleaned: true,
            diagnostics: vec![],
        })
    }

    async fn recover_orphaned_resources(&self) -> Result<OrphanRecoveryResponse, DaemonError> {
        Ok(OrphanRecoveryResponse {
            cleaned: false,
            diagnostics: vec![],
        })
    }
}

/// A Helper1-only peer: no runtime methods, not even the protocol query.
#[derive(Clone, Default)]
struct LegacyHelper(RuntimeHelper);

#[async_trait]
impl PrivilegedHelperClient for LegacyHelper {
    async fn apply(
        &self,
        plan: &KernelPlan,
    ) -> Result<routelane::backend::ApplyResponse, DaemonError> {
        self.0.apply(plan).await
    }
    async fn restore(
        &self,
        failed: &KernelPlan,
        previous: Option<&KernelPlan>,
    ) -> Result<RestoreResponse, DaemonError> {
        self.0.restore(failed, previous).await
    }
    async fn inspect(&self) -> Result<InspectResponse, DaemonError> {
        self.0.inspect().await
    }
    async fn cleanup(&self) -> Result<CleanupResponse, DaemonError> {
        self.0.cleanup().await
    }
    async fn recover_orphaned_resources(&self) -> Result<OrphanRecoveryResponse, DaemonError> {
        self.0.recover_orphaned_resources().await
    }
}

#[derive(Clone, Default)]
struct MemoryConfig(Arc<Mutex<(Option<Profile>, usize)>>);

impl ConfigRepository for MemoryConfig {
    fn load(&self) -> Result<Option<Profile>, DaemonError> {
        Ok(self.0.lock().unwrap().0.clone())
    }
    fn save(&self, desired: Option<&Profile>) -> Result<(), DaemonError> {
        let mut state = self.0.lock().unwrap();
        state.0 = desired.cloned();
        state.1 += 1;
        Ok(())
    }
}

fn profile() -> Profile {
    Profile {
        routing: Default::default(),
        id: ProfileId::from("default"),
        name: "Default".to_owned(),
        enabled: true,
        lanes: vec![],
        rules: vec![Rule {
            id: RuleId::from("deny-example"),
            enabled: true,
            priority: 10,
            source: RuleSource::Any,
            target: RuleTarget::Any,
            action: RuleAction::Block,
        }],
    }
}

type Service<H> = DaemonService<EmptyTopology, NoResolutions, H, MemoryConfig>;

fn service<H: PrivilegedHelperClient>(helper: H, config: MemoryConfig) -> Arc<Service<H>> {
    Arc::new(DaemonService::new(EmptyTopology, NoResolutions, helper, config).unwrap())
}

async fn status<R: ResolutionProvider, H: PrivilegedHelperClient>(
    service: &DaemonService<EmptyTopology, R, H, MemoryConfig>,
) -> DaemonStatus {
    let response = service
        .handle(DaemonEnvelope::new("status", DaemonRequest::GetStatus))
        .await;
    match response.result {
        Some(DaemonResult::Status(status)) => status,
        other => panic!("unexpected status response {other:?} {:?}", response.error),
    }
}

#[tokio::test]
async fn preview_pins_dns_and_later_changes_warn_without_reauthorizing() {
    use routelane::health::DiagnosticCode;
    #[derive(Clone)]
    struct Answers(Arc<Mutex<Option<&'static str>>>);
    #[async_trait]
    impl ResolutionProvider for Answers {
        async fn snapshot(&self, _: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
            let address = self
                .0
                .lock()
                .unwrap()
                .ok_or_else(|| DaemonError::helper("DNS unavailable"))?;
            Ok(ResolutionSnapshot::from_rule(
                "deny-example".into(),
                vec![address.parse().unwrap()],
            ))
        }
    }
    let helper = RuntimeHelper::default();
    let answers = Answers(Arc::new(Mutex::new(Some("192.0.2.1/32"))));
    let service = DaemonService::new(
        EmptyTopology,
        answers.clone(),
        helper.clone(),
        MemoryConfig::default(),
    )
    .unwrap();
    let mut profile = profile();
    profile.rules[0].target = RuleTarget::Domain("example.org".into());
    let preview = service.preview_profile(profile.clone()).await.unwrap();
    let approved = preview.policy_hash;
    *answers.0.lock().unwrap() = Some("192.0.2.2/32");
    let request = DaemonRequest::ApplyPreviewed {
        profile,
        preview: Box::new(preview),
    };
    let response = service
        .handle(DaemonEnvelope::new("bound", request.clone()))
        .await;
    assert!(response.error.is_none(), "{:?}", response.error);
    assert_eq!(
        service.state().await.primary.grant.unwrap().policy_hash,
        approved
    );
    let replay = service.handle(DaemonEnvelope::new("again", request)).await;
    assert_eq!(replay.error.unwrap().code, "DAEMON_PREVIEW_STALE");
    for (answer, expected) in [
        (
            Some("192.0.2.2/32"),
            Some(DiagnosticCode::DnsAnswersChanged),
        ),
        (None, Some(DiagnosticCode::DnsLookupFailed)),
        (Some("192.0.2.1/32"), None),
    ] {
        *answers.0.lock().unwrap() = answer;
        service.check_domain_answers().await;
        let status = service
            .handle(DaemonEnvelope::new("status", DaemonRequest::GetStatus))
            .await;
        let Some(DaemonResult::Status(status)) = status.result else {
            panic!("missing status")
        };
        assert_eq!(status.health.diagnostics.first().map(|d| d.code), expected);
        assert_eq!(status.generation, 1);
    }
    assert_eq!(helper.0.lock().unwrap().activations, 1);
}

type Addresses = Vec<&'static str>;

/// Scripted answers per rule.
#[derive(Clone, Default)]
struct Answers(Arc<Mutex<Vec<(&'static str, Addresses)>>>);

#[async_trait]
impl ResolutionProvider for Answers {
    async fn snapshot(&self, _: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
        let mut snapshot = ResolutionSnapshot::empty();
        for (rule, addresses) in self.0.lock().unwrap().iter() {
            let addresses = addresses.iter().map(|a| a.parse().unwrap()).collect();
            snapshot.insert((*rule).into(), addresses);
        }
        Ok(snapshot)
    }
}

#[tokio::test]
async fn dns_warning_names_only_domains_with_unrouted_addresses() {
    use routelane::health::DiagnosticCode;
    let answers = Answers::default();
    let set = |one: &[&'static str], two: &[&'static str]| {
        *answers.0.lock().unwrap() = vec![("one", one.to_vec()), ("two", two.to_vec())];
    };
    set(
        &["192.0.2.1/32", "192.0.2.2/32", "2001:db8::1/128"],
        &["192.0.2.2/32"],
    );
    let service = DaemonService::new(
        EmptyTopology,
        answers.clone(),
        RuntimeHelper::default(),
        MemoryConfig::default(),
    )
    .unwrap();
    let mut profile = profile();
    let rule = profile.rules.remove(0);
    for (id, domain) in [("one", "one.example"), ("two", "two.example")] {
        profile.rules.push(Rule {
            id: id.into(),
            target: RuleTarget::Domain(domain.into()),
            ..rule.clone()
        });
    }
    service.apply_profile(profile).await.unwrap();

    // Fewer addresses, or one another rule already treats the same way, still
    // follow the active rules.
    for (one, two) in [
        (vec!["192.0.2.1/32"], vec!["192.0.2.2/32"]),
        (vec!["192.0.2.2/32"], vec!["192.0.2.1/32"]),
    ] {
        set(&one, &two);
        service.check_domain_answers().await;
        assert_eq!(status(&service).await.health.diagnostics, vec![]);
    }

    set(&["192.0.2.1/32"], &["192.0.2.2/32", "192.0.2.9/32"]);
    service.check_domain_answers().await;
    let health = status(&service).await.health;
    let [warning] = health.diagnostics.as_slice() else {
        panic!("expected one warning: {health:?}");
    };
    assert_eq!(warning.code, DiagnosticCode::DnsAnswersChanged);
    assert_eq!(warning.domains, ["two.example"]);
    assert!(warning.technical_detail.contains("192.0.2.9"));
    assert!(!warning.technical_detail.contains("192.0.2.2"));

    set(&["192.0.2.1/32"], &["192.0.2.2/32"]);
    service.check_domain_answers().await;
    assert_eq!(status(&service).await.health.diagnostics, vec![]);
}

/// One site sent to the primary, one blocked.
fn site_profile(automatic: bool) -> Profile {
    let mut profile = profile();
    let rule = profile.rules.remove(0);
    for (id, action) in [("open", RuleAction::Direct), ("shut", RuleAction::Block)] {
        profile.rules.push(Rule {
            id: id.into(),
            target: RuleTarget::Domain(format!("{id}.example")),
            action,
            ..rule.clone()
        });
    }
    profile.routing.automatic_addresses = automatic;
    profile
}

#[tokio::test]
async fn automatic_addresses_join_an_opted_in_site_without_a_warning() {
    let answers = Answers::default();
    let set = |open: &[&'static str], shut: &[&'static str]| {
        *answers.0.lock().unwrap() = vec![("open", open.to_vec()), ("shut", shut.to_vec())];
    };
    set(&["203.0.113.1/32"], &["203.0.113.2/32"]);
    let helper = RuntimeHelper::default();
    let service = DaemonService::new(
        EmptyTopology,
        answers.clone(),
        helper.clone(),
        MemoryConfig::default(),
    )
    .unwrap();
    service.apply_profile(site_profile(true)).await.unwrap();
    let grant = service.state().await.primary.grant;

    // A captive portal's private answer is never offered.
    set(&["203.0.113.7/32", "10.0.0.1/32"], &["203.0.113.2/32"]);
    service.check_domain_answers().await;
    assert_eq!(
        helper.0.lock().unwrap().extensions,
        [["open 203.0.113.7/32"]]
    );
    set(&["203.0.113.7/32"], &["203.0.113.2/32"]);
    service.check_domain_answers().await;
    let after = status(&service).await;
    assert_eq!(after.health.diagnostics, vec![]);
    assert_eq!(after.generation, 2);
    assert_eq!(after.applied_profile_id, Some(ProfileId::from("default")));
    assert_eq!(after.primary.grant, grant);
    // Covered now: nothing more is asked for.
    assert_eq!(helper.0.lock().unwrap().extensions.len(), 1);

    // A blocked site is never extended; the user hears about it instead.
    set(&["203.0.113.7/32"], &["203.0.113.9/32"]);
    service.check_domain_answers().await;
    assert_eq!(helper.0.lock().unwrap().extensions.len(), 1);
    let [warning] = &status(&service).await.health.diagnostics[..] else {
        panic!("expected one warning");
    };
    assert_eq!(warning.domains, ["shut.example"]);
}

#[tokio::test]
async fn a_new_address_is_only_reported_when_it_cannot_be_added() {
    for (automatic, asked) in [(false, 0), (true, 1)] {
        let answers = Answers::default();
        let set = |open: &'static str| {
            *answers.0.lock().unwrap() =
                vec![("open", vec![open]), ("shut", vec!["203.0.113.2/32"])];
        };
        set("203.0.113.1/32");
        let helper = RuntimeHelper::default();
        helper.0.lock().unwrap().refuse_extension = true;
        let service = DaemonService::new(
            EmptyTopology,
            answers.clone(),
            helper.clone(),
            MemoryConfig::default(),
        )
        .unwrap();
        service
            .apply_profile(site_profile(automatic))
            .await
            .unwrap();
        set("203.0.113.7/32");
        service.check_domain_answers().await;
        assert_eq!(helper.0.lock().unwrap().extensions.len(), asked);
        let after = status(&service).await;
        assert_eq!(after.generation, 1);
        assert_eq!(after.health.diagnostics[0].domains, ["open.example"]);
    }
}

/// Two DNS servers that disagree about a name must not make every reapply
/// pointless: the next approved preview covers what was seen since the last.
#[tokio::test]
async fn reapplying_covers_the_addresses_seen_since_the_last_apply() {
    let answers = Answers::default();
    let set = |addresses: &[&'static str]| {
        *answers.0.lock().unwrap() = vec![("deny-example", addresses.to_vec())];
    };
    let service = DaemonService::new(
        EmptyTopology,
        answers.clone(),
        RuntimeHelper::default(),
        MemoryConfig::default(),
    )
    .unwrap();
    let mut profile = profile();
    profile.rules[0].target = RuleTarget::Domain("example.org".into());
    let apply = || async {
        let preview = service.preview_profile(profile.clone()).await.unwrap();
        let approved = preview.policy_hash;
        let request = DaemonRequest::ApplyPreviewed {
            profile: profile.clone(),
            preview: Box::new(preview),
        };
        let response = service.handle(DaemonEnvelope::new("apply", request)).await;
        assert!(response.error.is_none(), "{:?}", response.error);
        let state = service.state().await;
        assert_eq!(state.primary.grant.unwrap().policy_hash, approved);
        let mut targets = Vec::new();
        for rule in &state.applied.unwrap().plan().rules {
            if let CompiledTarget::Network(network) = &rule.target {
                targets.push(network.to_string());
            }
        }
        targets.sort();
        targets
    };
    let warned = || async {
        service.check_domain_answers().await;
        !status(&service).await.health.diagnostics.is_empty()
    };

    set(&["192.0.2.1/32"]);
    assert_eq!(apply().await, ["192.0.2.1/32"]);
    // A captive portal's private answer is reported but never remembered.
    set(&["10.0.0.1/32"]);
    assert!(warned().await);
    set(&["192.0.2.2/32"]);
    assert!(warned().await);
    // Observing alone extends nothing.
    assert_eq!(service.state().await.generation, 1);

    set(&["192.0.2.1/32"]);
    assert_eq!(apply().await, ["192.0.2.1/32", "192.0.2.2/32"]);
    set(&["192.0.2.2/32"]);
    assert!(!warned().await);

    set(&["192.0.2.3/32"]);
    assert!(warned().await);
    // Turning routing off forgets everything.
    service.deactivate().await.unwrap();
    set(&["192.0.2.4/32"]);
    assert_eq!(apply().await, ["192.0.2.4/32"]);
}

/// One resolver for the system and one answer per connection.
struct SplitDns;

#[async_trait]
impl ResolutionProvider for SplitDns {
    async fn snapshot(&self, _: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
        Ok(ResolutionSnapshot::from_rule(
            "deny-example".into(),
            vec!["192.0.2.1/32".parse().unwrap()],
        ))
    }
    async fn host_answers(&self, host: &str) -> Result<Vec<IpAddr>, DaemonError> {
        match host {
            "example.org" => Ok(vec!["192.0.2.1".parse().unwrap()]),
            _ => Err(DaemonError::helper("no such name")),
        }
    }
    async fn interface_answers(&self, host: &str, interfaces: &[String]) -> Vec<Vec<IpAddr>> {
        interfaces
            .iter()
            .map(|interface| match (host, interface.as_str()) {
                ("unknown.example", _) => vec![],
                (_, "eth0") => vec!["192.0.2.1".parse().unwrap()],
                (_, "eth1") => vec!["198.51.100.9".parse().unwrap()],
                _ => vec![],
            })
            .collect()
    }
}

#[tokio::test]
async fn explaining_a_site_reports_every_answer_and_changes_nothing() {
    let helper = RuntimeHelper::default();
    let service = DaemonService::new(
        EmptyTopology,
        SplitDns,
        helper.clone(),
        MemoryConfig::default(),
    )
    .unwrap();
    let mut profile = profile();
    profile.rules[0].target = RuleTarget::Domain("example.org".into());
    for (id, interface) in [("a", "eth0"), ("b", "eth1"), ("c", "eth2")] {
        profile.lanes.push(Lane {
            id: id.into(),
            name: id.to_owned(),
            interface: interface.into(),
            fallback_lane: None,
            failure_policy: LaneFailurePolicy::Block,
        });
    }
    let explain = |host: &'static str| {
        service.handle(DaemonEnvelope::new(
            "explain",
            DaemonRequest::ExplainDestination { host: host.into() },
        ))
    };
    let report = |response: routelane::ipc::DaemonResponse| match response.result {
        Some(DaemonResult::Destination(report)) => report,
        other => panic!("unexpected {other:?} {:?}", response.error),
    };

    let off = report(explain("example.org").await);
    assert!(!off.active);
    assert_eq!(off.addresses[0].exit, DestinationExit::System);

    service.apply_profile(profile).await.unwrap();
    let before = service.state().await;
    let on = report(explain("https://Example.org/login").await);
    assert_eq!(on.host, "example.org");
    assert!(on.active);
    assert!(on.dns_differs());
    let lanes = on
        .dns
        .iter()
        .map(|a| a.lane_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(lanes, ["a", "b"]);
    let rows = on
        .addresses
        .iter()
        .map(|a| (a.address.to_string(), a.exit.clone(), a.current))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            ("192.0.2.1".to_owned(), DestinationExit::Blocked, true),
            ("198.51.100.9".to_owned(), DestinationExit::System, false),
        ]
    );
    assert_eq!(on.addresses[0].rule_id, Some("deny-example".into()));

    let literal = report(explain("192.0.2.1").await);
    assert!(literal.dns.is_empty() && literal.addresses[0].current);
    // Only a connection's own DNS knows this name.
    let partial = report(explain("lab.example").await);
    assert!(partial.addresses.iter().all(|address| !address.current));

    for (host, code) in [
        ("*.example.org", "DAEMON_PROFILE_INVALID"),
        ("unknown.example", "DAEMON_HELPER_FAILED"),
    ] {
        let error = explain(host).await.error.unwrap();
        assert_eq!(error.code, code, "{host}");
    }
    let after = service.state().await;
    assert_eq!(after.generation, before.generation);
    assert_eq!(after.event_sequence, before.event_sequence);
    assert_eq!(helper.0.lock().unwrap().activations, 1);
}

/// Records who was asked for which site. Only `eth1` is connected.
#[derive(Clone, Default)]
struct AskedDns(Arc<Mutex<Vec<String>>>);

#[async_trait]
impl TopologyProvider for AskedDns {
    async fn snapshot(&self, _: &Profile) -> Result<TopologySnapshot, DaemonError> {
        Ok(routelane::backend::parse_topology(routelane::backend::TopologyInput {
            links: br#"[{"ifindex":3,"ifname":"eth1","flags":["UP","LOWER_UP"],"operstate":"UP"}]"#,
            addresses: br#"[{"ifindex":3,"ifname":"eth1","addr_info":[{"family":"inet","local":"192.168.0.2","scope":"global"}]}]"#,
            routes_v4: br#"[{"dst":"default","dev":"eth1","gateway":"192.168.0.1"}]"#,
            routes_v6: b"[]",
            rules_v4: b"[]",
            rules_v6: b"[]",
        })
        .unwrap())
    }
}

#[async_trait]
impl ResolutionProvider for AskedDns {
    async fn snapshot(&self, profile: &Profile) -> Result<ResolutionSnapshot, DaemonError> {
        self.snapshot_through(profile, &Default::default()).await
    }
    async fn snapshot_through(
        &self,
        profile: &Profile,
        connections: &std::collections::BTreeMap<RuleId, String>,
    ) -> Result<ResolutionSnapshot, DaemonError> {
        let mut snapshot = ResolutionSnapshot::empty();
        for rule in &profile.rules {
            let asked = connections.get(&rule.id).map_or("system", String::as_str);
            self.0
                .lock()
                .unwrap()
                .push(format!("{} {asked}", rule.id.as_str()));
            snapshot.insert(rule.id.clone(), vec!["192.0.2.1/32".parse().unwrap()]);
        }
        Ok(snapshot)
    }
    async fn host_answers(&self, _: &str) -> Result<Vec<IpAddr>, DaemonError> {
        Ok(vec!["192.0.2.1".parse().unwrap()])
    }
    async fn interface_answers(&self, _: &str, interfaces: &[String]) -> Vec<Vec<IpAddr>> {
        self.0.lock().unwrap().extend_from_slice(interfaces);
        vec![vec!["192.0.2.1".parse().unwrap()]; interfaces.len()]
    }
}

#[tokio::test]
async fn a_site_is_looked_up_on_the_connection_of_its_rule() {
    let mut profile = profile();
    let rule = profile.rules.remove(0);
    for (id, interface) in [("off", "eth0"), ("vinn", "eth1")] {
        profile.lanes.push(Lane {
            id: id.into(),
            name: id.to_owned(),
            interface: interface.into(),
            fallback_lane: None,
            failure_policy: LaneFailurePolicy::Block,
        });
    }
    for (id, action) in [
        ("away", RuleAction::Route("off".into())),
        ("routed", RuleAction::Route("vinn".into())),
        ("primary", RuleAction::Direct),
        ("shut", RuleAction::Block),
    ] {
        profile.rules.push(Rule {
            id: id.into(),
            target: RuleTarget::Domain(format!("{id}.example")),
            action,
            ..rule.clone()
        });
    }
    profile.routing.primary = routelane::domain::PrimarySelection::Lane("vinn".into());
    let dns = AskedDns::default();
    let service = DaemonService::new(
        dns.clone(),
        dns.clone(),
        RuntimeHelper::default(),
        MemoryConfig::default(),
    )
    .unwrap();
    let asked = || std::mem::take(&mut *dns.0.lock().unwrap());

    service.preview_profile(profile.clone()).await.unwrap();
    assert_eq!(
        asked(),
        [
            "away system",
            "routed system",
            "primary system",
            "shut system"
        ]
    );
    profile.routing.rule_dns = true;
    service.preview_profile(profile.clone()).await.unwrap();
    // A blocked site has no connection; an absent one cannot be asked.
    let expected = ["away system", "routed eth1", "primary eth1", "shut system"];
    assert_eq!(asked(), expected);

    service.apply_profile(profile).await.unwrap();
    assert_eq!(asked(), expected);
    service.check_domain_answers().await;
    assert_eq!(asked(), expected);

    // The site check must not tell the other connection's DNS either.
    for (host, interfaces) in [
        ("routed.example", vec!["eth1"]),
        ("www.routed.example", vec!["eth1"]),
        ("shut.example", vec!["eth0", "eth1"]),
        ("other.example", vec!["eth0", "eth1"]),
    ] {
        service.explain_destination(host).await.unwrap();
        assert_eq!(asked(), interfaces, "{host}");
    }
}

/// The helper hides another user's rules: this daemon must not read that as
/// "no rule", and an authorized switch-off must still work.
#[tokio::test]
async fn another_users_routing_is_not_explained_as_having_no_rules() {
    let helper = RuntimeHelper::default();
    service(helper.clone(), MemoryConfig::default())
        .apply_profile(profile())
        .await
        .unwrap();
    {
        let mut state = helper.0.lock().unwrap();
        let plan = state.live.as_mut().unwrap();
        plan.rules.clear();
        let shown = plan.content_hash();
        let grant = state.runtime.grant.as_mut().unwrap();
        grant.owner_uid = 424_242;
        grant.policy_hash = shown;
    }
    let other = service(helper.clone(), MemoryConfig::default());
    let error = other.explain_destination("192.0.2.1").await.unwrap_err();
    assert_eq!(error.code(), "DAEMON_OTHER_USER_ACTIVE");
    assert!(other.state().await.applied.is_some());
    other.deactivate().await.unwrap();
    assert!(helper.0.lock().unwrap().live.is_none());
}

#[tokio::test]
async fn helper_transition_updates_status_without_gui() {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    let mut events = service.subscribe();

    let automatic = helper.transition(RuntimePhase::Armed);
    service.on_runtime_changed(automatic).await;

    let status = status(&service).await;
    assert_eq!(status.generation, 2);
    assert_eq!(status.primary.generation, status.generation);
    assert_eq!(status.primary.phase, RuntimePhase::Armed);
    assert_eq!(
        status.primary.decision.unwrap().effective.v4,
        FamilyExit::Blocked
    );
    match events.recv().await.unwrap() {
        DaemonEvent::PrimaryChanged {
            sequence,
            generation,
            primary,
        } => {
            assert!(sequence > 1);
            assert_eq!(generation, 2);
            assert_eq!(primary.generation, 2);
        }
        other => panic!("expected PrimaryChanged, got {other:?}"),
    }
}

#[tokio::test]
async fn reactivation_after_cleanup_uses_the_helpers_empty_generation() {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    let automatic = helper.transition(RuntimePhase::Armed);
    service.on_runtime_changed(automatic).await;
    assert_eq!(service.state().await.generation, 2);
    let mut events = service.subscribe();
    let before = service.state().await.event_sequence;

    for _ in 0..2 {
        service.deactivate().await.unwrap();
        let inactive = service.state().await;
        let applied = service.apply_profile(profile()).await.unwrap();
        assert!(inactive.applied.is_none());
        assert_eq!(inactive.generation, 0);
        assert_eq!(inactive.primary.generation, 0);
        assert!(inactive.event_sequence > before);
        assert!(matches!(
            events.recv().await.unwrap(),
            DaemonEvent::StateChanged { generation: 0, .. }
        ));

        assert_eq!(applied.generation, 1);
        let active = service.state().await;
        assert_eq!(active.generation, 1);
        assert_eq!(active.primary.generation, 1);
        assert!(active.applied.is_some());
        assert!(active.last_error.is_none());
        assert!(active.event_sequence > inactive.event_sequence);
        assert!(matches!(
            events.recv().await.unwrap(),
            DaemonEvent::StateChanged { generation: 1, .. }
        ));
    }
}

#[tokio::test]
async fn queued_runtime_announcement_cannot_rearm_a_cleaned_runtime() {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    let queued = helper.transition(RuntimePhase::Armed);
    service.on_runtime_changed(queued.clone()).await;
    service.deactivate().await.unwrap();

    service.on_runtime_changed(queued).await;
    let inactive = service.state().await;
    assert_eq!(inactive.generation, 0);
    assert_eq!(inactive.primary.phase, RuntimePhase::Inactive);
    assert!(inactive.applied.is_none());
    assert!(inactive.applied_profile.is_none());
    assert!(inactive.primary.grant.is_none());
}

#[tokio::test]
async fn daemon_restart_reconciles_valid_runtime() {
    let helper = RuntimeHelper::default();
    let config = MemoryConfig::default();
    service(helper.clone(), config.clone())
        .apply_profile(profile())
        .await
        .unwrap();
    helper.transition(RuntimePhase::Armed);
    // The desired profile changes on disk; it must not be presented as applied.
    let mut edited = profile();
    edited.name = "Edited".into();
    config.save(Some(&edited)).unwrap();

    let restarted = service(helper.clone(), config);
    let status = status(&restarted).await;
    assert_eq!(status.generation, 2);
    assert_eq!(status.primary.generation, 2);
    assert_eq!(status.primary.phase, RuntimePhase::Armed);
    assert_eq!(status.primary, helper.0.lock().unwrap().runtime);
    assert!(restarted.state().await.applied_profile.is_none());
}

#[tokio::test]
async fn old_protocol_is_rejected_before_mutation() {
    let helper = RuntimeHelper::default();
    let config = MemoryConfig::default();
    let service = service(helper.clone(), config.clone());
    let response = service
        .handle(DaemonEnvelope {
            protocol_version: 1,
            request_id: "old".into(),
            request: DaemonRequest::ApplyProfile(profile()),
        })
        .await;
    assert_eq!(
        response.error.unwrap().code,
        "IPC_UNSUPPORTED_PROTOCOL_VERSION"
    );
    assert_eq!(helper.0.lock().unwrap().activations, 0);
    assert_eq!(config.0.lock().unwrap().1, 0);
}

#[tokio::test]
async fn protocol2_peers_are_rejected_before_mutation() {
    assert_eq!((IPC_PROTOCOL_VERSION, RUNTIME_PROTOCOL_VERSION), (5, 3));
    // A protocol-2 GUI/CLI request.
    let helper = RuntimeHelper::default();
    let config = MemoryConfig::default();
    let response = service(helper.clone(), config.clone())
        .handle(DaemonEnvelope {
            protocol_version: 2,
            request_id: "old".into(),
            request: DaemonRequest::ApplyProfile(profile()),
        })
        .await;
    assert_eq!(
        response.error.unwrap().code,
        "IPC_UNSUPPORTED_PROTOCOL_VERSION"
    );
    assert_eq!(config.0.lock().unwrap().1, 0);
    assert_eq!(helper.0.lock().unwrap().activations, 0);

    // A Helper1-only peer and a Helper2 peer that reports protocol 2 (or an
    // unknown newer one): mismatch before the desired profile is saved or
    // the kernel is touched, with no retry and no downgrade.
    let legacy = LegacyHelper::default();
    let reports_two = RuntimeHelper::default();
    reports_two.0.lock().unwrap().protocol = Some(2);
    let reports_four = RuntimeHelper::default();
    reports_four.0.lock().unwrap().protocol = Some(4);
    for (name, state) in [
        ("legacy", rejected_before_mutation(legacy.clone()).await),
        ("two", rejected_before_mutation(reports_two.clone()).await),
        ("four", rejected_before_mutation(reports_four.clone()).await),
    ] {
        assert!(state.desired.is_none(), "{name}");
        assert!(state.applied.is_none(), "{name}");
    }
    for helper in [&legacy.0, &reports_two, &reports_four] {
        let helper = helper.0.lock().unwrap();
        assert_eq!((helper.activations, helper.cleanups), (0, 0));
    }
    for helper in [&reports_two, &reports_four] {
        assert_eq!(
            helper.0.lock().unwrap().protocol_queries,
            2,
            "one per request"
        );
    }
}

/// Apply and deactivate against an incompatible helper.
async fn rejected_before_mutation<H: PrivilegedHelperClient>(
    helper: H,
) -> routelane::daemon::DaemonState {
    let config = MemoryConfig::default();
    let service = service(helper, config.clone());
    let error = service.apply_profile(profile()).await.unwrap_err();
    assert_eq!(error.code(), "DAEMON_HELPER_PROTOCOL_MISMATCH");
    assert!(error.message().contains("routelane-helper"));
    let config_saves_after_request = config.0.lock().unwrap().1;
    assert_eq!(config_saves_after_request, 0);
    let error = service.deactivate().await.unwrap_err();
    assert_eq!(error.code(), "DAEMON_HELPER_PROTOCOL_MISMATCH");
    assert_eq!(config.0.lock().unwrap().1, 0);
    service.state().await
}

#[tokio::test]
async fn status_reports_applied_not_saved_mode() {
    let helper = RuntimeHelper::default();
    let config = MemoryConfig::default();
    let service = service(helper.clone(), config.clone());
    service.apply_profile(profile()).await.unwrap();
    let armed = status(&service).await;
    assert_eq!(
        armed.primary.unmatched_traffic,
        Some(UnmatchedTraffic::PreserveSystem)
    );

    // A broader mode is saved but its activation fails: the helper stays
    // Armed with the mode it authorized.
    helper.0.lock().unwrap().fail_activation = true;
    let mut broad = profile();
    broad.routing.unmatched_traffic = UnmatchedTraffic::UsePrimary;
    service.apply_profile(broad).await.unwrap_err();
    let saved = config.0.lock().unwrap().0.clone().unwrap();
    assert_eq!(
        saved.routing.unmatched_traffic,
        UnmatchedTraffic::UsePrimary
    );

    // An automatic transition, a helper restart and a daemon restart keep it.
    let automatic = helper.transition(RuntimePhase::Armed);
    service.on_runtime_changed(automatic).await;
    service.resync_runtime().await;
    let restarted = self::service(helper.clone(), config);
    for current in [status(&service).await, status(&restarted).await] {
        assert_eq!(current.primary.phase, RuntimePhase::Armed);
        assert_eq!(
            current.primary.unmatched_traffic,
            Some(UnmatchedTraffic::PreserveSystem)
        );
    }
}

#[tokio::test]
async fn helper_mode_must_pair_with_its_plan() {
    let helper = RuntimeHelper::default();
    helper.0.lock().unwrap().wrong_mode = true;
    let service = service(helper.clone(), MemoryConfig::default());
    let error = service.apply_profile(profile()).await.unwrap_err();
    assert_eq!(error.code(), "DAEMON_HELPER_RESPONSE_MISMATCH");
    assert_eq!(
        helper.0.lock().unwrap().restores,
        vec!["receipt-0".to_owned()]
    );
    assert!(service.state().await.applied.is_none());
}

#[tokio::test]
async fn stale_helper_generation_cannot_replace_new_status() {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    let first = helper.0.lock().unwrap().runtime.clone();
    let newer = helper.transition(RuntimePhase::Armed);
    service.on_runtime_changed(newer.clone()).await;
    service.on_runtime_changed(first).await;
    let status = status(&service).await;
    assert_eq!(status.generation, 2);
    assert_eq!(status.primary, newer);
}

#[tokio::test]
async fn transition_failure_is_not_healthy() {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    let degraded = helper.transition(RuntimePhase::Degraded);
    service.on_runtime_changed(degraded).await;
    let status = status(&service).await;
    let failed_status = &status.primary;
    assert_ne!(failed_status.phase, RuntimePhase::Armed);
    assert_ne!(status.health.state, HealthState::Healthy);
    assert!(status.primary.last_error.is_some());
}

#[tokio::test]
async fn activation_with_another_policy_is_restored_with_its_receipt() {
    let helper = RuntimeHelper::default();
    helper.0.lock().unwrap().wrong_policy = true;
    let service = service(helper.clone(), MemoryConfig::default());
    let error = service.apply_profile(profile()).await.unwrap_err();
    assert_eq!(error.code(), "DAEMON_HELPER_RESPONSE_MISMATCH");
    {
        let state = helper.0.lock().unwrap();
        assert_eq!(state.restores, vec!["receipt-0".to_owned()]);
        assert!(state.live.is_none());
    }
    assert!(service.state().await.applied.is_none());
}

#[tokio::test]
async fn helper_reappearing_resyncs_from_inspect() {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    // A transition happened while the daemon missed the announcement.
    helper.transition(RuntimePhase::Armed);
    service.resync_runtime().await;
    let status = status(&service).await;
    assert_eq!(status.generation, 2);
    assert_eq!(status.primary.generation, 2);
}

fn edited_profile() -> Profile {
    let mut edited = profile();
    edited.rules[0].target = RuleTarget::Ip("203.0.113.7".parse().unwrap());
    edited
}

/// A profile that is armed, then an edit whose activation is rolled back.
async fn rolled_back_edit() -> (RuntimeHelper, Arc<Service<RuntimeHelper>>) {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    helper.0.lock().unwrap().announced.clear();
    helper.0.lock().unwrap().wrong_policy = true;
    let error = service.apply_profile(edited_profile()).await.unwrap_err();
    assert_eq!(error.code(), "DAEMON_HELPER_RESPONSE_MISMATCH");
    helper.0.lock().unwrap().wrong_policy = false;
    (helper, service)
}

#[tokio::test]
async fn a_rolled_back_apply_keeps_the_restored_profile_through_queued_announcements() {
    let (helper, service) = rolled_back_edit().await;
    let announced = helper.0.lock().unwrap().announced.clone();
    assert_eq!(
        announced.iter().map(|s| s.generation).collect::<Vec<_>>(),
        [2, 3],
        "the rejected activation, then the restored policy"
    );
    for status in announced {
        service.on_runtime_changed(status).await;
        let state = service.state().await;
        assert_eq!(state.applied_profile, Some(profile()));
        assert_eq!(state.primary, helper.0.lock().unwrap().runtime);
    }
    assert_eq!(status(&service).await.health.state, HealthState::Healthy);
}

#[tokio::test]
async fn a_rolled_back_apply_can_be_retried_before_any_announcement() {
    let (_, service) = rolled_back_edit().await;
    let state = service.state().await;
    assert_eq!(state.generation, 3, "the restored policy's generation");
    assert_eq!(state.applied_profile, Some(profile()));
    assert_eq!(
        state.last_error.unwrap().code,
        "DAEMON_HELPER_RESPONSE_MISMATCH",
        "the failure stays visible"
    );
    assert_ne!(state.health.state, HealthState::Healthy);
    service.apply_profile(edited_profile()).await.unwrap();
    assert_eq!(
        service.state().await.applied_profile,
        Some(edited_profile())
    );
}

/// Armed at generation 2, then cleaned by someone other than this daemon.
async fn cleaned_elsewhere() -> (RuntimeHelper, Arc<Service<RuntimeHelper>>) {
    let helper = RuntimeHelper::default();
    let service = service(helper.clone(), MemoryConfig::default());
    service.apply_profile(profile()).await.unwrap();
    service
        .on_runtime_changed(helper.transition(RuntimePhase::Armed))
        .await;
    assert_eq!(service.state().await.generation, 2);
    helper.cleanup().await.unwrap();
    (helper, service)
}

async fn assert_noticed_and_reusable(service: &Service<RuntimeHelper>) {
    let state = service.state().await;
    assert!(state.applied.is_none());
    assert!(state.applied_profile.is_none());
    assert_eq!(state.generation, 0);
    assert_eq!(state.health.state, HealthState::Inactive);
    assert_eq!(state.primary.phase, RuntimePhase::Inactive);
    assert_eq!(state.desired, Some(profile()), "the saved profile stays");
    service.apply_profile(profile()).await.unwrap();
}

#[tokio::test]
async fn a_cleanup_by_another_client_is_noticed_from_its_announcement() {
    let (_, service) = cleaned_elsewhere().await;
    let mut events = service.subscribe();
    service.on_runtime_changed(RuntimeStatus::default()).await;
    assert!(matches!(
        events.try_recv().expect("clients are told"),
        DaemonEvent::PrimaryChanged { generation: 0, .. }
    ));
    assert_noticed_and_reusable(&service).await;
}

#[tokio::test]
async fn a_cleanup_whose_announcement_was_missed_is_noticed_by_the_next_status() {
    let (_, service) = cleaned_elsewhere().await;
    let status = status(&service).await;
    assert_eq!(status.applied_profile_id, None);
    assert_eq!(status.generation, 0);
    assert_eq!(status.health.state, HealthState::Inactive);
    assert_noticed_and_reusable(&service).await;
}

#[tokio::test]
async fn a_runtime_rearmed_by_another_client_replaces_the_old_generation() {
    let (helper, service) = cleaned_elsewhere().await;
    helper
        .activate_runtime(&RuntimeActivation {
            protocol_version: RUNTIME_PROTOCOL_VERSION,
            profile: edited_profile(),
            resolutions: ResolutionSnapshot::empty(),
            expected_generation: 0,
        })
        .await
        .unwrap();
    // The cleanup's own announcement was coalesced away.
    let armed = helper.0.lock().unwrap().runtime.clone();
    service.on_runtime_changed(armed.clone()).await;
    let state = service.state().await;
    assert_eq!(state.generation, 1);
    assert_eq!(state.primary, armed);
    assert_eq!(state.applied.unwrap().plan().generation, 1);
    assert!(
        state.applied_profile.is_none(),
        "another client's policy is not presented as this profile"
    );
}

#[tokio::test]
async fn resources_left_without_a_plan_are_reported_for_recovery() {
    let (helper, service) = cleaned_elsewhere().await;
    helper.0.lock().unwrap().orphaned = true;
    service.on_runtime_changed(RuntimeStatus::default()).await;
    let state = service.state().await;
    assert!(state.applied.is_none());
    assert_eq!(state.last_error.unwrap().code, "DAEMON_ORPHANED_RESOURCES");
    assert_eq!(
        service.apply_profile(profile()).await.unwrap_err().code(),
        "DAEMON_ORPHANED_RESOURCES"
    );
    // The guided recovery is available and leads back to a clean state.
    helper.0.lock().unwrap().orphaned = false;
    service.recover_orphaned_resources().await.unwrap();
    service.apply_profile(profile()).await.unwrap();
}
