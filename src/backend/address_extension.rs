//! Adds newly resolved addresses to an armed policy without another
//! authorization. Only a profile that opted in allows it, and only for the
//! connection its own domain rules already name; see
//! `docs/superpowers/specs/2026-12-25-automatic-addresses-design.md`.

use std::net::IpAddr;

use ipnet::IpNet;
use serde::{Deserialize, Serialize};

use super::{PrivilegedError, ResolutionSnapshot, RuntimeStatus};
use crate::domain::{Profile, Rule, RuleTarget};

/// Added addresses one rule may gather until the next authorization.
pub(crate) const MAX_ADDED_PER_RULE: usize = 64;
/// Added addresses all rules together may gather.
pub(crate) const MAX_ADDED: usize = 512;
/// Upper bound for one extension request.
pub const MAX_EXTENSION_JSON_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddressExtension {
    pub protocol_version: u32,
    pub expected_generation: u64,
    pub addresses: ResolutionSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressExtensionResponse {
    pub status: RuntimeStatus,
    /// What the policy now routes in addition; the rest was skipped.
    pub added: ResolutionSnapshot,
}

/// An extension holds only what its profile allows; checked again whenever a
/// journaled one is loaded.
pub(crate) fn is_authorized(profile: &Profile, extended: &ResolutionSnapshot) -> bool {
    extended.is_empty()
        || (profile.routing.automatic_addresses
            && extended.iter().map(|(_, added)| added.len()).sum::<usize>() <= MAX_ADDED
            && extended.iter().all(|(id, added)| {
                added.len() <= MAX_ADDED_PER_RULE
                    && profile
                        .rules
                        .iter()
                        .any(|rule| rule.id == *id && rule.routes_site())
                    && added.iter().all(is_public_host)
            }))
}

/// The requested addresses that may join their rules now. `routed` is what the
/// policy routes already, `extended` the part of it added earlier.
pub(crate) fn admit(
    profile: &Profile,
    routed: &ResolutionSnapshot,
    extended: &ResolutionSnapshot,
    requested: &ResolutionSnapshot,
    connected: &[IpNet],
    assigned: &[IpAddr],
) -> Result<ResolutionSnapshot, PrivilegedError> {
    if !profile.routing.automatic_addresses {
        return Err(PrivilegedError::new(
            "the armed policy does not allow automatic addresses",
        ));
    }
    let mut rules = profile
        .rules
        .iter()
        .filter(|rule| requested.addresses(&rule.id).is_some())
        .collect::<Vec<_>>();
    if rules.len() != requested.iter().count() || !rules.iter().all(|rule| rule.routes_site()) {
        return Err(PrivilegedError::new(
            "automatic addresses may only join enabled site rules with a connection",
        ));
    }
    rules.sort_by(|left, right| left.execution_cmp(right));

    let mut total = extended.iter().map(|(_, added)| added.len()).sum::<usize>();
    let mut routed = routed.clone();
    let mut admitted = ResolutionSnapshot::empty();
    for rule in rules {
        let mut count = extended.addresses(&rule.id).map_or(0, <[_]>::len);
        let mut added = Vec::new();
        for address in requested.addresses(&rule.id).unwrap_or_default() {
            if total + added.len() >= MAX_ADDED || count >= MAX_ADDED_PER_RULE {
                break;
            }
            let known = routed
                .addresses(&rule.id)
                .is_some_and(|known| known.contains(address));
            if known
                || added.contains(address)
                || !is_public_host(address)
                || connected
                    .iter()
                    .any(|network| network.contains(&address.addr()))
                || assigned.contains(&address.addr())
                || is_claimed(profile, &routed, rule, address)
            {
                continue;
            }
            added.push(*address);
            count += 1;
        }
        if added.is_empty() {
            continue;
        }
        added.sort_unstable();
        let addition = ResolutionSnapshot::from_rule(rule.id.clone(), added);
        let candidate = routed.merged(&addition);
        // An application rule can make the order of a later block ambiguous.
        if super::check_application_blocks(profile, &candidate).is_err() {
            continue;
        }
        total += addition.iter().map(|(_, added)| added.len()).sum::<usize>();
        routed = candidate;
        admitted = admitted.merged(&addition);
    }
    Ok(admitted)
}

/// Another enabled rule names this very address and does something else with
/// it. Sites share addresses; the one that already has it keeps it.
fn is_claimed(
    profile: &Profile,
    routed: &ResolutionSnapshot,
    rule: &Rule,
    address: &IpNet,
) -> bool {
    profile
        .rules
        .iter()
        .filter(|other| other.enabled && other.id != rule.id && other.action != rule.action)
        .any(|other| match &other.target {
            RuleTarget::Ip(ip) => *ip == address.addr(),
            RuleTarget::Domain(_) => routed
                .addresses(&other.id)
                .is_some_and(|known| known.contains(address)),
            _ => false,
        })
}

fn is_public_host(address: &IpNet) -> bool {
    address.prefix_len() == address.max_prefix_len() && is_public_address(address.addr())
}

/// A captive portal or filter may briefly answer with a local address. Only
/// the current answer may name one; it is never carried into a later apply.
pub(crate) fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(a == 0
                || a >= 240
                || v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_multicast()
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_address(IpAddr::V4(v4)),
            None => {
                !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local())
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        InterfaceSelector, Lane, LaneFailurePolicy, RuleAction, RuleId, RuleSource,
    };

    fn rule(id: &str, priority: u32, target: RuleTarget, action: RuleAction) -> Rule {
        Rule {
            id: id.into(),
            enabled: true,
            priority,
            source: RuleSource::Any,
            target,
            action,
        }
    }

    fn site(id: &str, priority: u32, lane: &str) -> Rule {
        rule(
            id,
            priority,
            RuleTarget::Domain(format!("{id}.example")),
            RuleAction::Route(lane.into()),
        )
    }

    fn profile(rules: Vec<Rule>) -> Profile {
        let mut profile = Profile {
            routing: Default::default(),
            id: "default".into(),
            name: "Default".into(),
            enabled: true,
            lanes: ["a", "b"]
                .map(|id| Lane {
                    id: id.into(),
                    name: id.into(),
                    interface: InterfaceSelector::from(id),
                    fallback_lane: None,
                    failure_policy: LaneFailurePolicy::Block,
                })
                .to_vec(),
            rules,
        };
        profile.routing.automatic_addresses = true;
        profile
    }

    fn addresses(entries: &[(&str, &[&str])]) -> ResolutionSnapshot {
        let mut snapshot = ResolutionSnapshot::empty();
        for (id, values) in entries {
            let values = values.iter().map(|value| value.parse().unwrap()).collect();
            snapshot.insert(RuleId::from(*id), values);
        }
        snapshot
    }

    fn admitted(profile: &Profile, requested: &ResolutionSnapshot) -> ResolutionSnapshot {
        let none = ResolutionSnapshot::empty();
        admit(profile, &none, &none, requested, &[], &[]).unwrap()
    }

    #[test]
    fn new_public_addresses_join_their_own_rule() {
        let profile = profile(vec![site("one", 1, "a")]);
        let requested = addresses(&[("one", &["203.0.113.7/32", "2001:db8::7/128"])]);
        assert_eq!(admitted(&profile, &requested), requested);
    }

    #[test]
    fn nothing_joins_without_the_opt_in() {
        let mut profile = profile(vec![site("one", 1, "a")]);
        profile.routing.automatic_addresses = false;
        let requested = addresses(&[("one", &["203.0.113.7/32"])]);
        let none = ResolutionSnapshot::empty();
        assert!(admit(&profile, &none, &none, &requested, &[], &[]).is_err());
        assert!(!is_authorized(&profile, &requested));
        assert!(is_authorized(&profile, &none));
    }

    #[test]
    fn only_enabled_site_rules_with_a_connection_can_grow() {
        let mut disabled = site("disabled", 1, "a");
        disabled.enabled = false;
        let blocked = Rule {
            action: RuleAction::Block,
            ..site("blocked", 2, "a")
        };
        let fixed = rule(
            "fixed",
            3,
            RuleTarget::Ip("203.0.113.1".parse().unwrap()),
            RuleAction::Route("a".into()),
        );
        let profile = profile(vec![disabled, blocked, fixed]);
        let none = ResolutionSnapshot::empty();
        for id in ["disabled", "blocked", "fixed", "missing"] {
            let requested = addresses(&[(id, &["203.0.113.7/32"])]);
            assert!(
                admit(&profile, &none, &none, &requested, &[], &[]).is_err(),
                "{id}"
            );
            assert!(!is_authorized(&profile, &requested), "{id}");
        }
    }

    #[test]
    fn local_wide_and_own_addresses_are_skipped() {
        let profile = profile(vec![site("one", 1, "a")]);
        let requested = addresses(&[(
            "one",
            &[
                "10.0.0.1/32",
                "127.0.0.1/32",
                "0.1.2.3/32",
                "240.0.0.1/32",
                "fe80::1/128",
                "::ffff:192.168.1.1/128",
                "203.0.113.0/24",
                "0.0.0.0/0",
                "198.51.100.9/32",
                "203.0.113.200/32",
                "203.0.113.7/32",
            ],
        )]);
        let none = ResolutionSnapshot::empty();
        let admitted = admit(
            &profile,
            &none,
            &none,
            &requested,
            &["198.51.100.0/24".parse().unwrap()],
            &["203.0.113.200".parse().unwrap()],
        )
        .unwrap();
        assert_eq!(admitted, addresses(&[("one", &["203.0.113.7/32"])]));
    }

    #[test]
    fn an_address_another_rule_treats_differently_stays_there() {
        let profile = profile(vec![
            site("one", 1, "a"),
            site("two", 2, "b"),
            site("same", 3, "a"),
            rule(
                "deny",
                4,
                RuleTarget::Ip("203.0.113.4".parse().unwrap()),
                RuleAction::Block,
            ),
        ]);
        let routed = addresses(&[("two", &["203.0.113.2/32"]), ("same", &["203.0.113.3/32"])]);
        let requested = addresses(&[
            (
                "one",
                &[
                    "203.0.113.2/32",
                    "203.0.113.3/32",
                    "203.0.113.4/32",
                    "203.0.113.5/32",
                ],
            ),
            // Asked for twice in one request: the first rule keeps it.
            ("two", &["203.0.113.5/32"]),
        ]);
        let none = ResolutionSnapshot::empty();
        assert_eq!(
            admit(&profile, &routed, &none, &requested, &[], &[]).unwrap(),
            addresses(&[("one", &["203.0.113.3/32", "203.0.113.5/32"])])
        );
    }

    #[test]
    fn additions_stop_at_the_limits() {
        let many = |third: u8, count: usize| -> Vec<IpNet> {
            (0..count)
                .map(|index| format!("203.0.{third}.{index}/32").parse().unwrap())
                .collect()
        };
        let rules = (0..10)
            .map(|index| site(&format!("s{index}"), index, "a"))
            .collect();
        let profile = profile(rules);
        let mut extended = ResolutionSnapshot::empty();
        extended.insert("s0".into(), many(0, 60));
        let mut requested = ResolutionSnapshot::empty();
        for index in 0..10u8 {
            requested.insert(format!("s{index}").as_str().into(), many(index + 1, 100));
        }
        let admitted = admit(&profile, &extended, &extended, &requested, &[], &[]).unwrap();
        let count = |id: &str| admitted.addresses(&id.into()).map_or(0, <[_]>::len);
        assert_eq!(count("s0"), MAX_ADDED_PER_RULE - 60);
        assert_eq!(count("s1"), MAX_ADDED_PER_RULE);
        let all = extended.merged(&admitted);
        assert_eq!(all.iter().map(|(_, a)| a.len()).sum::<usize>(), MAX_ADDED);
        assert!(is_authorized(&profile, &all));
    }

    #[test]
    fn an_addition_never_makes_an_application_policy_ambiguous() {
        let application = Rule {
            source: RuleSource::Application(crate::domain::ApplicationSelector {
                desktop_id: None,
                executable_path: "/usr/bin/browser".into(),
                include_children: true,
                launch: None,
            }),
            ..rule("app", 1, RuleTarget::Any, RuleAction::Route("b".into()))
        };
        let profile = profile(vec![
            application,
            site("one", 2, "a"),
            site("two", 3, "a"),
            rule(
                "deny",
                4,
                RuleTarget::Cidr("203.0.113.0/24".parse().unwrap()),
                RuleAction::Block,
            ),
        ]);
        let requested = addresses(&[("one", &["203.0.113.7/32"]), ("two", &["198.51.100.7/32"])]);
        assert_eq!(
            admitted(&profile, &requested),
            addresses(&[("two", &["198.51.100.7/32"])])
        );
    }
}
