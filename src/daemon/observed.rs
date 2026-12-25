//! Domain addresses the resolver returned since the last apply. They change
//! nothing by themselves: the next preview offers them for approval, so a
//! name whose DNS servers disagree does not warn again after every reapply.

use std::collections::BTreeMap;
use std::net::IpAddr;

use ipnet::IpNet;

use crate::backend::ResolutionSnapshot;
use crate::domain::{Profile, RuleId, RuleTarget};

/// Newest addresses kept per domain.
const MAX_PER_DOMAIN: usize = 32;
/// Remembered addresses one preview may add in total.
const MAX_ADDED: usize = 1024;

/// Addresses per domain name, most recently seen last.
type Addresses = BTreeMap<String, Vec<IpNet>>;

#[derive(Debug, Default)]
pub(super) struct ObservedAnswers {
    latest: Addresses,
    since_apply: Addresses,
}

impl ObservedAnswers {
    pub(super) fn record(&mut self, profile: &Profile, answers: &ResolutionSnapshot) {
        self.latest.clear();
        for (rule_id, domain) in domain_rules(profile) {
            for address in answers.addresses(rule_id).unwrap_or_default() {
                if is_public(address.addr()) {
                    remember(&mut self.latest, domain, *address);
                    remember(&mut self.since_apply, domain, *address);
                }
            }
        }
    }

    /// `answers` plus what was seen for the same domains since the last apply.
    pub(super) fn extend(
        &self,
        profile: &Profile,
        answers: &ResolutionSnapshot,
    ) -> ResolutionSnapshot {
        let mut extended = answers.clone();
        let mut budget = MAX_ADDED;
        for (rule_id, domain) in domain_rules(profile) {
            let Some(current) = answers.addresses(rule_id) else {
                continue;
            };
            let mut addresses = current.to_vec();
            for address in self.since_apply.get(domain).into_iter().flatten().rev() {
                if budget > 0 && !current.contains(address) {
                    addresses.push(*address);
                    budget -= 1;
                }
            }
            addresses.sort_unstable();
            extended.insert(rule_id.clone(), addresses);
        }
        extended
    }

    /// A profile was applied: older observations are covered or outdated.
    pub(super) fn applied(&mut self) {
        self.since_apply = self.latest.clone();
    }

    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }
}

fn domain_rules(profile: &Profile) -> impl Iterator<Item = (&RuleId, &str)> {
    profile
        .rules
        .iter()
        .filter(|rule| rule.enabled)
        .filter_map(|rule| match &rule.target {
            RuleTarget::Domain(domain) => Some((&rule.id, domain.as_str())),
            _ => None,
        })
}

fn remember(addresses: &mut Addresses, domain: &str, address: IpNet) {
    let known = addresses.entry(domain.to_owned()).or_default();
    known.retain(|known| *known != address);
    known.push(address);
    if known.len() > MAX_PER_DOMAIN {
        known.remove(0);
    }
}

/// A captive portal or filter may briefly answer with a local address. Only
/// the current answer may name one; it is never carried into a later apply.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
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
    use crate::domain::{Rule, RuleAction, RuleSource};

    fn profile() -> Profile {
        Profile {
            routing: Default::default(),
            id: "default".into(),
            name: "Default".to_owned(),
            enabled: true,
            lanes: vec![],
            rules: vec![Rule {
                id: "one".into(),
                enabled: true,
                priority: 1,
                source: RuleSource::Any,
                target: RuleTarget::Domain("one.example".to_owned()),
                action: RuleAction::Block,
            }],
        }
    }

    fn answer(address: &str) -> ResolutionSnapshot {
        ResolutionSnapshot::from_rule(
            "one".into(),
            vec![address.parse::<IpAddr>().unwrap().into()],
        )
    }

    fn extended(observed: &ObservedAnswers, address: &str) -> Vec<String> {
        observed
            .extend(&profile(), &answer(address))
            .addresses(&"one".into())
            .unwrap()
            .iter()
            .map(|address| address.addr().to_string())
            .collect()
    }

    #[test]
    fn an_apply_drops_everything_but_the_latest_answer() {
        let mut observed = ObservedAnswers::default();
        observed.record(&profile(), &answer("192.0.2.1"));
        observed.record(&profile(), &answer("192.0.2.2"));
        assert_eq!(extended(&observed, "192.0.2.1"), ["192.0.2.1", "192.0.2.2"]);
        observed.applied();
        assert_eq!(extended(&observed, "192.0.2.3"), ["192.0.2.2", "192.0.2.3"]);
        observed.forget();
        assert_eq!(extended(&observed, "192.0.2.3"), ["192.0.2.3"]);
    }

    #[test]
    fn local_addresses_are_never_remembered() {
        let mut observed = ObservedAnswers::default();
        for address in [
            "10.0.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::ffff:192.168.1.1",
            "fe80::1",
            "fd00::1",
        ] {
            observed.record(&profile(), &answer(address));
        }
        assert_eq!(extended(&observed, "192.0.2.1"), ["192.0.2.1"]);
        // The current answer is used as it is.
        assert_eq!(extended(&observed, "10.0.0.1"), ["10.0.0.1"]);
    }

    #[test]
    fn a_fast_rotating_domain_keeps_only_its_newest_addresses() {
        let mut observed = ObservedAnswers::default();
        for last in 0..100 {
            observed.record(&profile(), &answer(&format!("192.0.2.{last}")));
        }
        let kept = extended(&observed, "192.0.2.99");
        assert_eq!(kept.len(), MAX_PER_DOMAIN);
        assert!(!kept.contains(&"192.0.2.67".to_owned()));
        assert!(kept.contains(&"192.0.2.68".to_owned()));
    }
}
