//! Where a new connection to an address leaves the computer under an applied
//! plan. It shares the renderer's own readiness and verdict helpers and walks
//! the output chain in the same order, so the answer follows the kernel rules.

use std::net::IpAddr;

use ipnet::IpNet;
use serde::{Deserialize, Serialize};

use super::nft_document::{primary_mark, ready, rule_mark};
use super::{CompiledTarget, IpFamily, KernelPlan};
use crate::domain::{LaneId, RuleId, UnmatchedTraffic};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum DestinationExit {
    Lane {
        lane_id: LaneId,
        interface: String,
    },
    /// No rule applies: the operating system's own default connection.
    System,
    /// This computer or a directly connected network.
    Local,
    Blocked,
}

/// The exit and, when an explicit rule decided it, that rule. Application
/// rules depend on the program, not the destination, and are left out.
pub(crate) fn destination_exit(
    plan: &KernelPlan,
    address: IpAddr,
) -> (DestinationExit, Option<RuleId>) {
    let host = IpNet::from(address);
    let control = match address {
        IpAddr::V4(v4) => v4.is_loopback() || (v4.octets()[..3] == [224, 0, 0]),
        IpAddr::V6(v6) => v6.is_loopback() || v6.segments()[0] == 0xff02,
    };
    if control || plan.local_addresses.contains(&address) {
        return (DestinationExit::Local, None);
    }
    let family = if address.is_ipv4() {
        IpFamily::V4
    } else {
        IpFamily::V6
    };
    let lane_exit = |mark: Option<u32>| {
        plan.lanes
            .iter()
            .find(|lane| Some(lane.mark) == mark && ready(lane, family))
            .map_or(DestinationExit::Blocked, |lane| DestinationExit::Lane {
                lane_id: lane.id.clone(),
                interface: lane.interface.clone(),
            })
    };
    let matched = plan.rules.iter().find(|rule| {
        rule.family == family
            && match &rule.target {
                CompiledTarget::Any => true,
                CompiledTarget::Network(network) => network.contains(&host),
                CompiledTarget::Cgroup(_) => false,
            }
    });
    if let Some(rule) = matched {
        return (lane_exit(rule_mark(plan, rule)), Some(rule.id.clone()));
    }
    let exit = if plan
        .local_networks
        .iter()
        .any(|network| network.contains(&host))
    {
        DestinationExit::Local
    } else {
        match plan.unmatched_traffic {
            UnmatchedTraffic::PreserveSystem => DestinationExit::System,
            UnmatchedTraffic::UsePrimary => lane_exit(primary_mark(plan, family)),
        }
    };
    (exit, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{
        compile_profile, CompiledAction, FamilyExit, InterfaceIdentity, LaneAvailability,
        ResolutionSnapshot, RouteMode, TopologySnapshot,
    };
    use crate::domain::{
        InterfaceSelector, Lane, LaneFailurePolicy, Profile, Rule, RuleAction, RuleSource,
        RuleTarget,
    };

    fn rule(id: &str, priority: u32, target: &str, action: RuleAction) -> Rule {
        Rule {
            id: id.into(),
            enabled: true,
            priority,
            source: RuleSource::Any,
            target: RuleTarget::Cidr(target.parse().unwrap()),
            action,
        }
    }

    fn plan(unmatched_traffic: UnmatchedTraffic) -> KernelPlan {
        let lane = |id: &str, interface: &str| Lane {
            id: id.into(),
            name: id.to_owned(),
            interface: InterfaceSelector::from(interface),
            fallback_lane: None,
            failure_policy: LaneFailurePolicy::Block,
        };
        let profile = Profile {
            routing: Default::default(),
            id: "default".into(),
            name: "Default".to_owned(),
            enabled: true,
            lanes: vec![lane("a", "eth0"), lane("b", "eth1")],
            rules: vec![
                rule("first", 1, "192.0.2.0/25", RuleAction::Route("b".into())),
                rule("later", 2, "192.0.2.0/24", RuleAction::Block),
                rule("direct", 3, "198.51.100.0/24", RuleAction::Direct),
                rule("lab", 4, "10.0.1.7/32", RuleAction::Route("b".into())),
            ],
        };
        let mut plan = compile_profile(
            &profile,
            &TopologySnapshot::empty(),
            &ResolutionSnapshot::empty(),
            1,
        )
        .unwrap();
        for (index, lane) in plan.lanes.iter_mut().enumerate() {
            lane.availability = LaneAvailability::Available;
            lane.identity = Some(InterfaceIdentity {
                ifindex: index as u32 + 2,
                name: lane.interface.clone(),
                kind: "[1]".to_owned(),
                hardware_address: Default::default(),
            });
            lane.route_v4 = Some(RouteMode::Device);
            lane.source_v4 = vec!["10.0.0.2".parse().unwrap()];
        }
        let mark = plan.lanes[1].mark;
        // The lanes came up after compiling, so give each rule its live verdict.
        for rule in &mut plan.rules {
            rule.action = match rule.id.as_str() {
                "first" | "lab" => CompiledAction::Mark(mark),
                "direct" => CompiledAction::Direct,
                _ => CompiledAction::Block,
            };
        }
        plan.primary.effective.v4 = FamilyExit::Lane("a".into());
        plan.unmatched_traffic = unmatched_traffic;
        plan.local_networks = vec!["10.0.1.0/24".parse().unwrap()];
        plan.local_addresses = vec!["10.0.0.2".parse().unwrap()];
        plan
    }

    fn lane(id: &str, interface: &str) -> DestinationExit {
        DestinationExit::Lane {
            lane_id: id.into(),
            interface: interface.to_owned(),
        }
    }

    #[test]
    fn the_exit_follows_the_kernel_rule_order() {
        use DestinationExit::*;
        let selective = plan(UnmatchedTraffic::PreserveSystem);
        for (address, exit, rule) in [
            // The first matching rule wins.
            ("192.0.2.1", lane("b", "eth1"), Some("first")),
            ("192.0.2.200", Blocked, Some("later")),
            ("198.51.100.1", lane("a", "eth0"), Some("direct")),
            // An explicit rule comes before the connected-network exception.
            ("10.0.1.7", lane("b", "eth1"), Some("lab")),
            ("10.0.1.8", Local, None),
            ("10.0.0.2", Local, None),
            ("127.0.0.1", Local, None),
            ("203.0.113.1", System, None),
            ("2001:db8::1", System, None),
        ] {
            let (actual, by) = destination_exit(&selective, address.parse().unwrap());
            assert_eq!(actual, exit, "{address}");
            assert_eq!(by, rule.map(Into::into), "{address}");
        }

        let everything = plan(UnmatchedTraffic::UsePrimary);
        let exit = |address: &str| destination_exit(&everything, address.parse().unwrap()).0;
        assert_eq!(exit("203.0.113.1"), lane("a", "eth0"));
        // The primary has no IPv6 exit, and nothing escapes to the system.
        assert_eq!(exit("2001:db8::1"), Blocked);
    }

    #[test]
    fn a_rule_for_a_connection_that_is_down_is_blocked_not_leaked() {
        let mut plan = plan(UnmatchedTraffic::PreserveSystem);
        plan.lanes[1].source_v4.clear();
        let (exit, rule) = destination_exit(&plan, "192.0.2.1".parse().unwrap());
        assert_eq!(exit, DestinationExit::Blocked);
        assert_eq!(rule, Some("first".into()));
    }
}
