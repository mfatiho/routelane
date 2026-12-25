use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use ipnet::IpNet;

use crate::domain::{
    validate_profile, DomainError, Lane, LaneFailurePolicy, LaneId, Profile, Rule, RuleAction,
    RuleId, RuleSource, RuleTarget,
};

use super::plan::{
    CompiledAction, CompiledRule, CompiledTarget, KernelPlan, LaneAvailability, LanePlan,
    ResolutionSnapshot, MARK_BASE, MARK_MAX, RULE_PRIORITY_BASE, TABLE_BASE,
};
use super::{FamilyExit, IpFamily, PrimaryDecision, PrimarySelector, TopologySnapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Application,
    WildcardDomain,
    ServicePack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Domain(DomainError),
    ProfileInactive,
    LaneSlotsExhausted,
    ApplicationBlockConflict {
        steering: RuleId,
        block: RuleId,
    },
    InvalidPrimaryExit {
        lane_id: LaneId,
        family: IpFamily,
    },
    DomainResolutionUnavailable(RuleId),
    UnsupportedCapability {
        rule_id: RuleId,
        capability: Capability,
    },
}

impl From<DomainError> for PlanError {
    fn from(error: DomainError) -> Self {
        Self::Domain(error)
    }
}

pub fn compile_profile_with_primary(
    profile: &Profile,
    topology: &TopologySnapshot,
    resolutions: &ResolutionSnapshot,
    primary: &PrimaryDecision,
    generation: u64,
) -> Result<KernelPlan, PlanError> {
    check_application_blocks(profile, resolutions)?;
    compile_profile_inner(profile, topology, resolutions, primary, generation, None)
}

pub fn compile_profile(
    profile: &Profile,
    topology: &TopologySnapshot,
    resolutions: &ResolutionSnapshot,
    generation: u64,
) -> Result<KernelPlan, PlanError> {
    let decision = PrimarySelector::new(profile, topology).update(
        &profile.routing,
        topology,
        std::time::Duration::ZERO,
    );
    check_application_blocks(profile, resolutions)?;
    compile_profile_inner(profile, topology, resolutions, &decision, generation, None)
}

/// The helper supplies only a validated, committed plan and the first slot
/// never assigned in this runtime. Preview builds start with a fresh range.
/// Whoever authorizes the profile runs `check_application_blocks` first; a
/// refresh does not, so an armed policy can always follow its lanes.
pub(super) fn compile_profile_inner(
    profile: &Profile,
    topology: &TopologySnapshot,
    resolutions: &ResolutionSnapshot,
    primary: &PrimaryDecision,
    generation: u64,
    live: Option<(&KernelPlan, u32)>,
) -> Result<KernelPlan, PlanError> {
    if !profile.enabled {
        return Err(PlanError::ProfileInactive);
    }
    validate_profile(profile)?;

    let mut lanes = profile.lanes.iter().collect::<Vec<_>>();
    lanes.sort_by(|left, right| left.id.cmp(&right.id));

    let mut next_slot = live.map_or(0, |(_, next)| next);
    let mut lane_plans = Vec::with_capacity(lanes.len());
    for lane in lanes {
        let previous = live.and_then(|(plan, _)| {
            plan.lanes
                .iter()
                .find(|old| old.id == lane.id && old.interface == lane.interface.as_str())
        });
        let slot = match previous {
            Some(old) => old.mark - MARK_BASE,
            None if next_slot <= MARK_MAX - MARK_BASE => {
                next_slot += 1;
                next_slot - 1
            }
            None => return Err(PlanError::LaneSlotsExhausted),
        };
        lane_plans.push(compile_lane(lane, topology, slot));
    }
    let profile_lanes_by_id = profile
        .lanes
        .iter()
        .map(|lane| (lane.id.clone(), lane))
        .collect::<BTreeMap<_, _>>();
    let lanes_by_id = lane_plans
        .iter()
        .map(|lane| (lane.id.clone(), lane))
        .collect::<BTreeMap<_, _>>();

    for (family, exit) in [
        (IpFamily::V4, &primary.effective.v4),
        (IpFamily::V6, &primary.effective.v6),
    ] {
        if let FamilyExit::Lane(id) = exit {
            let valid = lanes_by_id.get(id).is_some_and(|lane| {
                lane.identity.is_some()
                    && family_available(lane, family)
                    && match family {
                        IpFamily::V4 => !lane.source_v4.is_empty(),
                        IpFamily::V6 => !lane.source_v6.is_empty(),
                    }
            });
            if !valid {
                return Err(PlanError::InvalidPrimaryExit {
                    lane_id: id.clone(),
                    family,
                });
            }
        }
    }

    let mut rules = profile
        .rules
        .iter()
        .filter(|rule| rule.enabled)
        .collect::<Vec<_>>();
    rules.sort_by(|left, right| left.execution_cmp(right));

    let mut compiled_rules = Vec::new();
    let mut explicit_blocks = BTreeSet::new();
    for rule in rules {
        if matches!(rule.action, RuleAction::Block) {
            explicit_blocks.insert(&rule.id);
        }
        compile_rule(
            rule,
            resolutions,
            &profile_lanes_by_id,
            &lanes_by_id,
            primary,
            &mut compiled_rules,
        )?;
    }
    prioritize_applications(&mut compiled_rules, &explicit_blocks);

    // Distinct domains can resolve to the same network and verdict. Keep the
    // first match in execution order; never merge different actions or families.
    let mut verdicts = BTreeSet::new();
    compiled_rules.retain(|rule| verdicts.insert(rule.routing_key()));

    Ok(KernelPlan {
        unmatched_traffic: profile.routing.unmatched_traffic,
        primary: primary.clone(),
        local_networks: topology.connected_networks(),
        local_addresses: topology.assigned_addresses(),
        generation,
        profile_id: profile.id.clone(),
        lanes: lane_plans,
        rules: compiled_rules,
        stopped: vec![],
    })
}

/// How an earlier destination relates to a later explicit block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlap {
    None,
    Partial,
    Covers,
}

fn overlap(earlier: &CompiledTarget, block: &CompiledTarget) -> Overlap {
    match (earlier, block) {
        (CompiledTarget::Any, _) => Overlap::Covers,
        (CompiledTarget::Network(a), CompiledTarget::Network(b)) if a.contains(b) => {
            Overlap::Covers
        }
        (CompiledTarget::Network(a), CompiledTarget::Network(b)) if !b.contains(a) => Overlap::None,
        _ => Overlap::Partial,
    }
}

/// An application rule moves ahead of destination steering, but a destination
/// Block must still protect its traffic. Moving that block ahead of a partially
/// overlapping earlier route would also block other apps' traffic, so the
/// combination is refused. The answer covers every lane state: links coming and
/// going after authorization must never make an armed policy uncompilable.
pub(crate) fn check_application_blocks(
    profile: &Profile,
    resolutions: &ResolutionSnapshot,
) -> Result<(), PlanError> {
    let mut rules = profile
        .rules
        .iter()
        .filter(|rule| rule.enabled)
        .collect::<Vec<_>>();
    if !rules
        .iter()
        .any(|rule| matches!(rule.source, RuleSource::Application(_)))
    {
        return Ok(());
    }
    rules.sort_by(|left, right| left.execution_cmp(right));

    // (rule, target, the lane whose absence removes the rule from the plan)
    let mut steering: Vec<(&RuleId, CompiledTarget, Option<&LaneId>)> = Vec::new();
    for rule in rules {
        // Unresolved or unsupported targets are reported by the compiler.
        let targets = match (&rule.source, &rule.target) {
            (RuleSource::Application(_), _) => continue,
            (_, RuleTarget::Any) => vec![CompiledTarget::Any],
            (_, RuleTarget::Ip(address)) => vec![CompiledTarget::Network(host_network(*address))],
            (_, RuleTarget::Cidr(network)) => vec![CompiledTarget::Network(network.trunc())],
            (_, RuleTarget::Domain(_)) => resolutions
                .addresses(&rule.id)
                .unwrap_or_default()
                .iter()
                .map(|network| CompiledTarget::Network(network.trunc()))
                .collect(),
            _ => continue,
        };
        if !matches!(rule.action, RuleAction::Block) {
            let vanishes_with = match &rule.action {
                RuleAction::Route(id) => profile
                    .lanes
                    .iter()
                    .find(|lane| {
                        &lane.id == id && lane.failure_policy == LaneFailurePolicy::Inactive
                    })
                    .map(|lane| &lane.id),
                _ => None,
            };
            steering.extend(
                targets
                    .into_iter()
                    .map(|target| (&rule.id, target, vanishes_with)),
            );
            continue;
        }
        for target in &targets {
            // A cover hides the block from a partial overlap only if it is
            // there whenever that overlap is.
            let hidden = |lane: Option<&LaneId>| {
                steering.iter().any(|(_, earlier, vanishes_with)| {
                    overlap(earlier, target) == Overlap::Covers
                        && (vanishes_with.is_none() || *vanishes_with == lane)
                })
            };
            if let Some((id, ..)) = steering.iter().rev().find(|(_, earlier, lane)| {
                overlap(earlier, target) == Overlap::Partial && !hidden(*lane)
            }) {
                return Err(PlanError::ApplicationBlockConflict {
                    steering: (*id).clone(),
                    block: rule.id.clone(),
                });
            }
        }
    }
    Ok(())
}

/// Reachable explicit blocks, then applications, then the remaining rules in
/// execution order. A block behind any overlapping route keeps its place:
/// `check_application_blocks` has already refused the ambiguous cases.
fn prioritize_applications(rules: &mut Vec<CompiledRule>, explicit_blocks: &BTreeSet<&RuleId>) {
    let app_families = rules
        .iter()
        .filter(|r| matches!(r.target, CompiledTarget::Cgroup(_)))
        .map(|r| r.family)
        .collect::<BTreeSet<_>>();
    if app_families.is_empty() {
        return;
    }

    let mut applications = Vec::new();
    let mut ordinary: Vec<CompiledRule> = Vec::new();
    for rule in std::mem::take(rules) {
        if matches!(rule.target, CompiledTarget::Cgroup(_)) {
            applications.push(rule);
        } else if app_families.contains(&rule.family)
            && explicit_blocks.contains(&rule.id)
            && ordinary.iter().all(|earlier| {
                earlier.family != rule.family
                    || explicit_blocks.contains(&earlier.id)
                    || overlap(&earlier.target, &rule.target) == Overlap::None
            })
        {
            rules.push(rule);
        } else {
            ordinary.push(rule);
        }
    }
    rules.extend(applications);
    rules.extend(ordinary);
}

fn compile_lane(lane: &Lane, topology: &TopologySnapshot, slot: u32) -> LanePlan {
    let interface = lane.interface.as_str();
    let topology_entry = topology.interface(interface);
    let route_v4 = topology_entry
        .filter(|entry| !topology.is_observed() || entry.ready(IpFamily::V4))
        .and_then(|entry| entry.route_v4);
    let route_v6 = topology_entry
        .filter(|entry| !topology.is_observed() || entry.ready(IpFamily::V6))
        .and_then(|entry| entry.route_v6);

    LanePlan {
        identity: topology_entry.and_then(|entry| entry.identity.clone()),
        source_v4: topology_entry
            .map(|entry| entry.source_v4.clone())
            .unwrap_or_default(),
        source_v6: topology_entry
            .map(|entry| entry.source_v6.clone())
            .unwrap_or_default(),
        id: lane.id.clone(),
        interface: interface.to_owned(),
        route_v4,
        route_v6,
        availability: if route_v4.is_some() || route_v6.is_some() {
            LaneAvailability::Available
        } else {
            LaneAvailability::Unavailable
        },
        table: TABLE_BASE + slot,
        mark: MARK_BASE + slot,
        rule_priority: RULE_PRIORITY_BASE + slot,
        failure_policy: lane.failure_policy.clone(),
    }
}

fn compile_rule(
    rule: &Rule,
    resolutions: &ResolutionSnapshot,
    profile_lanes: &BTreeMap<LaneId, &Lane>,
    lane_plans: &BTreeMap<LaneId, &LanePlan>,
    primary: &PrimaryDecision,
    compiled_rules: &mut Vec<CompiledRule>,
) -> Result<(), PlanError> {
    let targets = match &rule.source {
        RuleSource::Application(_) => vec![CompiledTarget::Cgroup(format!(
            "routelane.apps/{}",
            rule.id.as_str()
        ))],
        RuleSource::Any => match &rule.target {
            RuleTarget::Any => vec![CompiledTarget::Any],
            RuleTarget::Ip(address) => vec![CompiledTarget::Network(host_network(*address))],
            RuleTarget::Cidr(network) => vec![CompiledTarget::Network(network.trunc())],
            RuleTarget::Domain(_) => {
                let mut addresses = resolutions
                    .addresses(&rule.id)
                    .ok_or_else(|| PlanError::DomainResolutionUnavailable(rule.id.clone()))?
                    .iter()
                    .map(|network| network.trunc())
                    .collect::<Vec<_>>();
                addresses.sort();
                addresses.dedup();
                addresses.into_iter().map(CompiledTarget::Network).collect()
            }
            RuleTarget::WildcardDomain(_) => {
                return Err(PlanError::UnsupportedCapability {
                    rule_id: rule.id.clone(),
                    capability: Capability::WildcardDomain,
                });
            }
            RuleTarget::ServicePack(_) => {
                return Err(PlanError::UnsupportedCapability {
                    rule_id: rule.id.clone(),
                    capability: Capability::ServicePack,
                });
            }
        },
    };
    for target in targets {
        let families: &[IpFamily] = match &target {
            CompiledTarget::Network(net) if net.addr().is_ipv4() => &[IpFamily::V4],
            CompiledTarget::Network(_) => &[IpFamily::V6],
            CompiledTarget::Any | CompiledTarget::Cgroup(_) => &[IpFamily::V4, IpFamily::V6],
        };
        for &family in families {
            if let Some(action) =
                compile_action(&rule.action, profile_lanes, lane_plans, primary, family)
            {
                compiled_rules.push(CompiledRule {
                    id: rule.id.clone(),
                    priority: rule.priority,
                    family,
                    target: target.clone(),
                    action,
                });
            }
        }
    }
    Ok(())
}

fn compile_action(
    action: &RuleAction,
    profile_lanes: &BTreeMap<LaneId, &Lane>,
    lane_plans: &BTreeMap<LaneId, &LanePlan>,
    primary: &PrimaryDecision,
    family: IpFamily,
) -> Option<CompiledAction> {
    match action {
        RuleAction::Route(lane_id) => {
            compile_route_action(lane_id, profile_lanes, lane_plans, primary, family)
        }
        RuleAction::Direct => Some(primary_action(primary, family, lane_plans)),
        RuleAction::Block => Some(CompiledAction::Block),
    }
}

fn compile_route_action(
    original_lane_id: &LaneId,
    profile_lanes: &BTreeMap<LaneId, &Lane>,
    lane_plans: &BTreeMap<LaneId, &LanePlan>,
    primary: &PrimaryDecision,
    family: IpFamily,
) -> Option<CompiledAction> {
    let original_lane = profile_lanes
        .get(original_lane_id)
        .expect("profile validation guarantees route lanes exist");
    let original_plan = lane_plans
        .get(original_lane_id)
        .expect("every profile lane has a lane plan");

    if family_available(original_plan, family) {
        return Some(CompiledAction::Mark(original_plan.mark));
    }

    let mut fallback_id = original_lane.fallback_lane.as_ref();
    while let Some(lane_id) = fallback_id {
        let fallback_plan = lane_plans
            .get(lane_id)
            .expect("profile validation guarantees fallback lanes exist");
        if family_available(fallback_plan, family) {
            return Some(CompiledAction::Mark(fallback_plan.mark));
        }
        fallback_id = profile_lanes
            .get(lane_id)
            .expect("profile validation guarantees fallback lanes exist")
            .fallback_lane
            .as_ref();
    }

    match original_lane.failure_policy {
        LaneFailurePolicy::Block => Some(CompiledAction::Block),
        LaneFailurePolicy::Direct => Some(primary_action(primary, family, lane_plans)),
        LaneFailurePolicy::Inactive => None,
    }
}

fn host_network(address: IpAddr) -> IpNet {
    IpNet::from(address)
}

fn family_available(lane: &LanePlan, family: IpFamily) -> bool {
    lane.availability == LaneAvailability::Available
        && match family {
            IpFamily::V4 => lane.route_v4.is_some(),
            IpFamily::V6 => lane.route_v6.is_some(),
        }
}

fn primary_action(
    primary: &PrimaryDecision,
    family: IpFamily,
    lanes: &BTreeMap<LaneId, &LanePlan>,
) -> CompiledAction {
    let exit = match family {
        IpFamily::V4 => &primary.effective.v4,
        IpFamily::V6 => &primary.effective.v6,
    };
    match exit {
        FamilyExit::Blocked => CompiledAction::Block,
        FamilyExit::Lane(id) => CompiledAction::Mark(lanes[id].mark),
    }
}
