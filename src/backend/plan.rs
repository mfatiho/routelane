use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use ipnet::IpNet;
use serde::{Deserialize, Serialize};

use super::{InterfaceIdentity, IpFamily, PrimaryDecision};
use crate::domain::{
    LaneFailurePolicy, LaneId, Profile, ProfileId, Rule, RuleAction, RuleId, RuleTarget,
    UnmatchedTraffic,
};

pub const TABLE_BASE: u32 = 20_000;
pub const TABLE_MAX: u32 = 20_099;
pub const MARK_BASE: u32 = 0x524c0001;
pub const MARK_MAX: u32 = 0x524c0064;
pub const RULE_PRIORITY_BASE: u32 = 10_000;
pub const RULE_PRIORITY_MAX: u32 = 10_099;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelPlan {
    /// What happens to new traffic that no enabled rule matches. Required:
    /// a plan without it is never read as either mode.
    pub unmatched_traffic: UnmatchedTraffic,
    pub primary: PrimaryDecision,
    pub local_networks: Vec<IpNet>,
    pub local_addresses: Vec<IpAddr>,
    pub generation: u64,
    pub profile_id: ProfileId,
    pub lanes: Vec<LanePlan>,
    pub rules: Vec<CompiledRule>,
    /// Connections whose quota is used up. Omitted while empty, so existing
    /// plans keep their hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped: Vec<StoppedConnection>,
}

/// Nothing may leave by this interface, except to its own networks. Named and
/// not indexed, like the counters of its quota: a modem that is plugged in
/// again must not come back open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoppedConnection {
    pub lane: LaneId,
    pub interface: String,
    pub local_networks: Vec<IpNet>,
}

impl KernelPlan {
    /// Current addresses of enabled domain rules that this plan does not send
    /// where the rule asks. Addresses that only disappeared are not a gap.
    pub(crate) fn unrouted_rule_addresses<'a>(
        &self,
        profile: &'a Profile,
        answers: &ResolutionSnapshot,
    ) -> Vec<(&'a Rule, Vec<IpNet>)> {
        profile
            .rules
            .iter()
            .filter(|rule| rule.enabled && matches!(rule.target, RuleTarget::Domain(_)))
            .filter_map(|rule| {
                let missing = answers
                    .addresses(&rule.id)
                    .unwrap_or_default()
                    .iter()
                    .filter(|address| !self.routes_domain_address(profile, rule, address))
                    .copied()
                    .collect::<Vec<_>>();
                (!missing.is_empty()).then_some((rule, missing))
            })
            .collect()
    }

    /// The same gap by domain name.
    pub(crate) fn unrouted_domain_addresses(
        &self,
        profile: &Profile,
        answers: &ResolutionSnapshot,
    ) -> BTreeMap<String, Vec<IpNet>> {
        let mut unrouted = BTreeMap::<String, Vec<IpNet>>::new();
        for (rule, missing) in self.unrouted_rule_addresses(profile, answers) {
            let RuleTarget::Domain(domain) = &rule.target else {
                continue;
            };
            let known = unrouted.entry(domain.clone()).or_default();
            known.extend(missing);
            known.sort_unstable();
            known.dedup();
        }
        unrouted
    }

    fn routes_domain_address(&self, profile: &Profile, rule: &Rule, address: &IpNet) -> bool {
        let family = if address.addr().is_ipv4() {
            IpFamily::V4
        } else {
            IpFamily::V6
        };
        let own = self
            .rules
            .iter()
            .find(|compiled| compiled.id == rule.id && compiled.family == family)
            .map(|compiled| &compiled.action);
        // The compiler keeps one copy of an address shared by several rules,
        // so another rule with the same verdict covers it too.
        let covered = self.rules.iter().any(|compiled| {
            matches!(&compiled.target, CompiledTarget::Network(network) if network.contains(address))
                && own.is_none_or(|action| *action == compiled.action)
        });
        // A rule its unavailable connection switched off has nothing to update.
        let switched_off = own.is_none()
            && matches!(&rule.action, RuleAction::Route(id) if profile.lanes.iter().any(|lane| {
                lane.id == *id && lane.failure_policy == LaneFailurePolicy::Inactive
            }));
        covered || switched_off
    }

    /// Whether the two plans differ in nothing but their generation, rules and
    /// stopped connections, so that one ruleset can replace the other without
    /// touching a route.
    pub(crate) fn differs_only_in_rules(&self, other: &Self) -> bool {
        let without_rules = |plan: &Self| Self {
            generation: 0,
            rules: vec![],
            stopped: vec![],
            ..plan.clone()
        };
        without_rules(self) == without_rules(other)
    }

    pub fn content_hash(&self) -> PlanHash {
        #[derive(Serialize)]
        struct PolicyContent<'a> {
            unmatched_traffic: UnmatchedTraffic,
            primary: &'a PrimaryDecision,
            local_networks: &'a [IpNet],
            local_addresses: &'a [IpAddr],
            profile_id: &'a ProfileId,
            lanes: &'a [LanePlan],
            rules: &'a [CompiledRule],
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            stopped: &'a [StoppedConnection],
        }

        let content = PolicyContent {
            unmatched_traffic: self.unmatched_traffic,
            primary: &self.primary,
            local_networks: &self.local_networks,
            local_addresses: &self.local_addresses,
            profile_id: &self.profile_id,
            lanes: &self.lanes,
            rules: &self.rules,
            stopped: &self.stopped,
        };
        let canonical = serde_json::to_vec(&content)
            .expect("serializing kernel plan policy content cannot fail");

        PlanHash(*blake3::hash(&canonical).as_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanePlan {
    pub identity: Option<InterfaceIdentity>,
    pub source_v4: Vec<Ipv4Addr>,
    pub source_v6: Vec<Ipv6Addr>,
    pub id: LaneId,
    pub interface: String,
    pub route_v4: Option<RouteMode<Ipv4Addr>>,
    pub route_v6: Option<RouteMode<Ipv6Addr>>,
    pub availability: LaneAvailability,
    pub table: u32,
    pub mark: u32,
    pub rule_priority: u32,
    pub failure_policy: LaneFailurePolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RouteMode<A> {
    Via(A),
    Device,
}

impl<A> RouteMode<A> {
    pub fn gateway(&self) -> Option<&A> {
        match self {
            Self::Via(gateway) => Some(gateway),
            Self::Device => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaneAvailability {
    Available,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledRule {
    pub family: IpFamily,
    pub id: RuleId,
    pub priority: u32,
    pub target: CompiledTarget,
    pub action: CompiledAction,
}

impl CompiledRule {
    pub(crate) fn routing_key(&self) -> (IpFamily, CompiledTarget, CompiledAction) {
        let target = match &self.target {
            CompiledTarget::Network(network) => CompiledTarget::Network(network.trunc()),
            target => target.clone(),
        };
        (self.family, target, self.action.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CompiledTarget {
    Any,
    Cgroup(String),
    Network(IpNet),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CompiledAction {
    Mark(u32),
    Direct,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlanHash([u8; 32]);

impl PlanHash {
    pub(crate) fn of_bytes(canonical: &[u8]) -> Self {
        Self(*blake3::hash(canonical).as_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ResolutionSnapshot {
    rules: BTreeMap<RuleId, Vec<IpNet>>,
}

impl ResolutionSnapshot {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_rule(rule_id: RuleId, addresses: Vec<IpNet>) -> Self {
        Self {
            rules: BTreeMap::from([(rule_id, addresses)]),
        }
    }

    pub fn insert(&mut self, rule_id: RuleId, addresses: Vec<IpNet>) {
        self.rules.insert(rule_id, addresses);
    }

    pub fn addresses(&self, rule_id: &RuleId) -> Option<&[IpNet]> {
        self.rules.get(rule_id).map(Vec::as_slice)
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&RuleId, &[IpNet])> {
        self.rules
            .iter()
            .map(|(id, addresses)| (id, addresses.as_slice()))
    }

    /// Both snapshots' addresses, sorted and without repeats.
    pub(crate) fn merged(&self, other: &Self) -> Self {
        let mut merged = self.clone();
        for (id, addresses) in &other.rules {
            let known = merged.rules.entry(id.clone()).or_default();
            known.extend(addresses);
            known.sort_unstable();
            known.dedup();
        }
        merged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{compile_profile, TopologySnapshot};
    use crate::domain::{InterfaceSelector, Lane, RuleSource};

    fn lane(id: &str, interface: &str, failure_policy: LaneFailurePolicy) -> Lane {
        Lane {
            id: id.into(),
            name: id.to_owned(),
            interface: InterfaceSelector::from(interface),
            fallback_lane: None,
            failure_policy,
        }
    }

    fn domain_rule(id: &str, lane: &str) -> Rule {
        Rule {
            id: id.into(),
            enabled: true,
            priority: 10,
            source: RuleSource::Any,
            target: RuleTarget::Domain(format!("{id}.example")),
            action: RuleAction::Route(lane.into()),
        }
    }

    fn answers(entries: &[(&str, &[&str])]) -> ResolutionSnapshot {
        let mut snapshot = ResolutionSnapshot::empty();
        for (rule, addresses) in entries {
            let addresses = addresses.iter().map(|a| a.parse().unwrap()).collect();
            snapshot.insert((*rule).into(), addresses);
        }
        snapshot
    }

    #[test]
    fn unrouted_domain_addresses_respect_the_connection_each_rule_asks_for() {
        let profile = Profile {
            routing: Default::default(),
            id: "default".into(),
            name: "Default".to_owned(),
            enabled: true,
            lanes: vec![
                lane("a", "eth0", LaneFailurePolicy::Direct),
                lane("b", "eth1", LaneFailurePolicy::Direct),
                lane("off", "eth2", LaneFailurePolicy::Inactive),
            ],
            rules: vec![
                domain_rule("one", "a"),
                domain_rule("two", "b"),
                domain_rule("three", "off"),
            ],
        };
        let mut topology = TopologySnapshot::empty();
        topology.insert("eth0", Some("10.0.0.1".parse().unwrap()), None);
        topology.insert("eth1", Some("10.0.1.1".parse().unwrap()), None);
        let applied = answers(&[
            ("one", &["192.0.2.1/32"]),
            ("two", &["192.0.2.2/32"]),
            ("three", &["192.0.2.3/32"]),
        ]);
        let plan = compile_profile(&profile, &topology, &applied, 1).unwrap();
        assert!(plan
            .unrouted_domain_addresses(&profile, &applied)
            .is_empty());

        // "two" moved to an address that "one" sends through another
        // connection; "three" is off while its connection is missing.
        let moved = answers(&[
            ("one", &["192.0.2.1/32"]),
            ("two", &["192.0.2.1/32", "192.0.2.2/32"]),
            ("three", &["192.0.2.9/32"]),
        ]);
        assert_eq!(
            plan.unrouted_domain_addresses(&profile, &moved),
            BTreeMap::from([(
                "two.example".to_owned(),
                vec!["192.0.2.1/32".parse().unwrap()]
            )])
        );
    }
}
