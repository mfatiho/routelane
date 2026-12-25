use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{PrimarySelection, RoutingPolicy, Rule, RuleAction, RuleId, RuleSource, RuleTarget};

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

string_id!(ProfileId);
string_id!(LaneId);
string_id!(InterfaceSelector);

impl ProfileId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl LaneId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl InterfaceSelector {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaneFailurePolicy {
    Block,
    Direct,
    Inactive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lane {
    pub id: LaneId,
    #[serde(default)]
    pub name: String,
    pub interface: InterfaceSelector,
    pub fallback_lane: Option<LaneId>,
    pub failure_policy: LaneFailurePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub enabled: bool,
    pub lanes: Vec<Lane>,
    pub rules: Vec<Rule>,
    pub routing: RoutingPolicy,
}

impl Profile {
    /// Every site name with the rule that decides it: the first one, as for
    /// traffic. Application rules name no site for the rest of the computer.
    pub fn site_rules(&self) -> Vec<(String, &Rule)> {
        let mut rules = self
            .rules
            .iter()
            .filter(|rule| rule.enabled && rule.source == RuleSource::Any)
            .collect::<Vec<_>>();
        rules.sort_by(|left, right| left.execution_cmp(right));
        let mut seen = BTreeSet::new();
        rules
            .into_iter()
            .filter_map(|rule| match rule.target.normalized() {
                RuleTarget::Domain(name) => Some((name, rule)),
                _ => None,
            })
            .filter(|(name, _)| seen.insert(name.clone()))
            .collect()
    }

    /// The site names that `rule_dns` would keep to one connection, for a
    /// person to read. `None` is a primary that follows the system.
    pub fn site_connections(&self) -> BTreeMap<Option<LaneId>, BTreeSet<String>> {
        let mut connections = BTreeMap::<_, BTreeSet<_>>::new();
        for (name, rule) in self.site_rules() {
            let lane = match (&rule.action, &self.routing.primary) {
                (RuleAction::Route(lane), _) => Some(lane.clone()),
                (RuleAction::Direct, PrimarySelection::Lane(lane)) => Some(lane.clone()),
                (RuleAction::Direct, PrimarySelection::FollowSystemDefault) => None,
                (RuleAction::Block, _) => continue,
            };
            connections.entry(lane).or_default().insert(name);
        }
        connections
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    TooManyLanes { actual: usize, maximum: usize },
    TooManyRules { actual: usize, maximum: usize },
    DuplicateLaneId(LaneId),
    EmptyLaneName(LaneId),
    DuplicateLaneName(String),
    DuplicateRuleId(RuleId),
    DuplicateRule { existing: RuleId, duplicate: RuleId },
    InvalidApplicationRule(RuleId),
    EmptyApplicationExecutable(RuleId),
    DuplicateApplicationDesktopId(String),
    UnknownLane(LaneId),
    SelfReferentialFallback(LaneId),
    FallbackCycle(LaneId),
    PrimaryIsBackup(LaneId),
    DuplicateBackupLane(LaneId),
}

pub fn validate_profile(profile: &Profile) -> Result<(), DomainError> {
    if profile.lanes.len() > 100 {
        return Err(DomainError::TooManyLanes {
            actual: profile.lanes.len(),
            maximum: 100,
        });
    }

    if profile.rules.len() > 10_000 {
        return Err(DomainError::TooManyRules {
            actual: profile.rules.len(),
            maximum: 10_000,
        });
    }

    let mut lane_ids = BTreeSet::new();
    let mut lane_names = BTreeSet::new();
    for lane in &profile.lanes {
        if !lane_ids.insert(lane.id.clone()) {
            return Err(DomainError::DuplicateLaneId(lane.id.clone()));
        }
        let normalized_name =
            lane_name_key(&lane.name).ok_or_else(|| DomainError::EmptyLaneName(lane.id.clone()))?;
        if !lane_names.insert(normalized_name.clone()) {
            return Err(DomainError::DuplicateLaneName(normalized_name));
        }
    }

    let mut rule_ids = BTreeSet::new();
    profile.routing.validate(&profile.lanes)?;
    let mut application_desktop_ids = BTreeSet::new();
    let mut rule_contents = BTreeMap::new();
    for rule in &profile.rules {
        if !rule_ids.insert(rule.id.clone()) {
            return Err(DomainError::DuplicateRuleId(rule.id.clone()));
        }
        if let RuleSource::Application(selector) = &rule.source {
            if selector.executable_path.as_os_str().is_empty() {
                return Err(DomainError::EmptyApplicationExecutable(rule.id.clone()));
            }
            if !matches!(rule.target, RuleTarget::Any)
                || !matches!(rule.action, RuleAction::Route(_))
            {
                return Err(DomainError::InvalidApplicationRule(rule.id.clone()));
            }
            if let Some(desktop_id) = selector.desktop_id.as_deref().filter(|id| !id.is_empty()) {
                if !application_desktop_ids.insert(desktop_id.to_owned()) {
                    return Err(DomainError::DuplicateApplicationDesktopId(
                        desktop_id.to_owned(),
                    ));
                }
            }
        }
        if let Some(existing) = rule_contents.insert(rule.duplicate_key(), rule.id.clone()) {
            return Err(DomainError::DuplicateRule {
                existing,
                duplicate: rule.id.clone(),
            });
        }
    }

    for rule in &profile.rules {
        if let RuleAction::Route(lane_id) = &rule.action {
            if !lane_ids.contains(lane_id) {
                return Err(DomainError::UnknownLane(lane_id.clone()));
            }
        }
    }

    for lane in &profile.lanes {
        if let Some(fallback_lane) = &lane.fallback_lane {
            if !lane_ids.contains(fallback_lane) {
                return Err(DomainError::UnknownLane(fallback_lane.clone()));
            }
            if fallback_lane == &lane.id {
                return Err(DomainError::SelfReferentialFallback(lane.id.clone()));
            }
        }
    }

    for lane in &profile.lanes {
        let mut visited = BTreeSet::new();
        let mut current = &lane.id;
        while let Some(next) = profile
            .lanes
            .iter()
            .find(|candidate| candidate.id == *current)
            .and_then(|candidate| candidate.fallback_lane.as_ref())
        {
            if !visited.insert(current.clone()) || visited.contains(next) {
                return Err(DomainError::FallbackCycle(lane.id.clone()));
            }
            current = next;
        }
    }

    Ok(())
}

/// Finds the same routing intent while allowing an existing rule to edit itself.
pub fn find_duplicate_rule<'a>(
    profile: &'a Profile,
    candidate: &Rule,
    excluding: Option<&RuleId>,
) -> Option<&'a Rule> {
    let key = candidate.duplicate_key();
    profile
        .rules
        .iter()
        .find(|rule| excluding != Some(&rule.id) && rule.duplicate_key() == key)
}

pub fn canonical_lane_name(
    profile: &Profile,
    excluded_lane: Option<&LaneId>,
    input: &str,
) -> Result<String, DomainError> {
    let canonical = input.trim();
    let key = lane_name_key(canonical).ok_or_else(|| {
        DomainError::EmptyLaneName(
            excluded_lane
                .cloned()
                .unwrap_or_else(|| LaneId::from("new")),
        )
    })?;
    if profile.lanes.iter().any(|lane| {
        excluded_lane != Some(&lane.id) && lane_name_key(&lane.name).as_deref() == Some(&key)
    }) {
        return Err(DomainError::DuplicateLaneName(key));
    }
    Ok(canonical.to_owned())
}

fn lane_name_key(name: &str) -> Option<String> {
    let trimmed = name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
}

pub fn normalize_lane_names(profile: &mut Profile) {
    for lane in &mut profile.lanes {
        let trimmed = lane.name.trim();
        lane.name = if trimmed.is_empty() {
            lane.id.as_str().to_owned()
        } else {
            trimmed.to_owned()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{
        canonical_lane_name, validate_profile, DomainError, InterfaceSelector, Lane,
        LaneFailurePolicy, LaneId, Profile, ProfileId,
    };
    use crate::domain::{ApplicationSelector, Rule, RuleAction, RuleId, RuleSource, RuleTarget};
    use std::path::PathBuf;

    fn fixture_lane(id: &str, interface: &str) -> Lane {
        Lane {
            id: LaneId::from(id),
            name: id.to_owned(),
            interface: InterfaceSelector::from(interface),
            fallback_lane: None,
            failure_policy: LaneFailurePolicy::Inactive,
        }
    }

    fn fixture_rule(id: &str, priority: u32, target: RuleTarget, action: RuleAction) -> Rule {
        Rule {
            id: RuleId::from(id),
            enabled: true,
            priority,
            source: RuleSource::Any,
            target,
            action,
        }
    }

    fn fixture_profile(lanes: Vec<Lane>, rules: Vec<Rule>) -> Profile {
        Profile {
            routing: Default::default(),
            id: ProfileId::from("default"),
            name: "Default".to_owned(),
            enabled: true,
            lanes,
            rules,
        }
    }

    fn fixture_application_rule(target: RuleTarget, action: RuleAction) -> Rule {
        Rule {
            id: RuleId::from("browser"),
            enabled: true,
            priority: 10,
            source: RuleSource::Application(ApplicationSelector {
                desktop_id: Some("org.example.Browser".to_owned()),
                executable_path: PathBuf::from("/usr/bin/browser"),
                include_children: true,
                launch: None,
            }),
            target,
            action,
        }
    }

    #[test]
    fn profile_exposes_enabled_state_and_transparent_interface_selector() {
        let profile = fixture_profile(vec![fixture_lane("work", "wg0")], vec![]);

        assert!(profile.enabled);
        assert_eq!(profile.lanes[0].interface.as_str(), "wg0");
        assert_eq!(
            serde_json::to_string(&profile.lanes[0].interface).unwrap(),
            "\"wg0\""
        );
    }

    #[test]
    fn rejects_route_rule_that_references_missing_lane() {
        let profile = fixture_profile(
            vec![fixture_lane("work", "wg0")],
            vec![fixture_rule(
                "rule-a",
                10,
                RuleTarget::Cidr("203.0.113.0/24".parse().unwrap()),
                RuleAction::Route(LaneId::from("missing")),
            )],
        );

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::UnknownLane(LaneId::from("missing")))
        );
    }

    #[test]
    fn rejects_more_than_one_hundred_lanes() {
        let lanes = (0..101)
            .map(|n| fixture_lane(&format!("lane-{n}"), &format!("tun{n}")))
            .collect();
        let profile = fixture_profile(lanes, vec![]);

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::TooManyLanes {
                actual: 101,
                maximum: 100
            })
        );
    }

    #[test]
    fn rejects_more_than_ten_thousand_rules() {
        let rules = (0..10_001)
            .map(|n| fixture_rule(&format!("rule-{n}"), n, RuleTarget::Any, RuleAction::Direct))
            .collect();

        assert_eq!(
            validate_profile(&fixture_profile(vec![], rules)),
            Err(DomainError::TooManyRules {
                actual: 10_001,
                maximum: 10_000,
            })
        );
    }

    #[test]
    fn rejects_duplicate_lane_ids() {
        let profile = fixture_profile(
            vec![
                fixture_lane("duplicate", "tun0"),
                fixture_lane("duplicate", "tun1"),
            ],
            vec![],
        );

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::DuplicateLaneId(LaneId::from("duplicate")))
        );
    }

    #[test]
    fn rejects_missing_self_referential_and_cyclic_fallbacks() {
        let mut missing = fixture_profile(vec![fixture_lane("a", "tun0")], vec![]);
        missing.lanes[0].fallback_lane = Some(LaneId::from("missing"));
        assert_eq!(
            validate_profile(&missing),
            Err(DomainError::UnknownLane(LaneId::from("missing")))
        );

        let mut self_referential = fixture_profile(vec![fixture_lane("a", "tun0")], vec![]);
        self_referential.lanes[0].fallback_lane = Some(LaneId::from("a"));
        assert_eq!(
            validate_profile(&self_referential),
            Err(DomainError::SelfReferentialFallback(LaneId::from("a")))
        );

        let mut cyclic = fixture_profile(
            vec![fixture_lane("a", "tun0"), fixture_lane("b", "tun1")],
            vec![],
        );
        cyclic.lanes[0].fallback_lane = Some(LaneId::from("b"));
        cyclic.lanes[1].fallback_lane = Some(LaneId::from("a"));
        assert_eq!(
            validate_profile(&cyclic),
            Err(DomainError::FallbackCycle(LaneId::from("a")))
        );
    }

    #[test]
    fn rejects_duplicate_rule_ids() {
        let lane = fixture_lane("work", "wg0");
        let rule = fixture_rule(
            "duplicate",
            10,
            RuleTarget::Ip("203.0.113.7".parse().unwrap()),
            RuleAction::Direct,
        );
        let profile = fixture_profile(vec![lane], vec![rule.clone(), rule]);

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::DuplicateRuleId(RuleId::from("duplicate")))
        );
    }

    #[test]
    fn rejects_application_rule_with_a_destination_target() {
        let profile = fixture_profile(
            vec![fixture_lane("vinn", "tun0")],
            vec![fixture_application_rule(
                RuleTarget::Domain("example.com".to_owned()),
                RuleAction::Route(LaneId::from("vinn")),
            )],
        );

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::InvalidApplicationRule(RuleId::from("browser")))
        );
    }

    #[test]
    fn rejects_application_rule_without_a_route_lane() {
        let profile = fixture_profile(
            vec![fixture_lane("vinn", "tun0")],
            vec![fixture_application_rule(
                RuleTarget::Any,
                RuleAction::Direct,
            )],
        );

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::InvalidApplicationRule(RuleId::from("browser")))
        );
    }

    #[test]
    fn rejects_application_rule_without_an_executable_path() {
        let mut rule =
            fixture_application_rule(RuleTarget::Any, RuleAction::Route(LaneId::from("vinn")));
        let RuleSource::Application(selector) = &mut rule.source else {
            unreachable!();
        };
        selector.executable_path = PathBuf::new();
        let profile = fixture_profile(vec![fixture_lane("vinn", "tun0")], vec![rule]);

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::EmptyApplicationExecutable(RuleId::from(
                "browser"
            )))
        );
    }

    #[test]
    fn rejects_duplicate_application_desktop_ids() {
        let action = RuleAction::Route(LaneId::from("vinn"));
        let mut duplicate = fixture_application_rule(RuleTarget::Any, action.clone());
        duplicate.id = RuleId::from("browser-two");
        let profile = fixture_profile(
            vec![fixture_lane("vinn", "tun0")],
            vec![fixture_application_rule(RuleTarget::Any, action), duplicate],
        );

        assert_eq!(
            validate_profile(&profile),
            Err(DomainError::DuplicateApplicationDesktopId(
                "org.example.Browser".to_owned()
            ))
        );
    }

    #[test]
    fn rejects_empty_and_case_insensitive_duplicate_lane_names() {
        let mut empty = fixture_profile(vec![fixture_lane("a", "tun0")], vec![]);
        empty.lanes[0].name = "   ".to_owned();
        assert_eq!(
            validate_profile(&empty),
            Err(DomainError::EmptyLaneName(LaneId::from("a")))
        );

        let mut duplicate = fixture_profile(
            vec![fixture_lane("a", "tun0"), fixture_lane("b", "tun1")],
            vec![],
        );
        duplicate.lanes[0].name = "Work".to_owned();
        duplicate.lanes[1].name = " work ".to_owned();
        assert_eq!(
            validate_profile(&duplicate),
            Err(DomainError::DuplicateLaneName("work".to_owned()))
        );
    }

    #[test]
    fn lane_name_validation_uses_unicode_lowercase_keys() {
        let mut profile = fixture_profile(vec![fixture_lane("a", "tun0")], vec![]);
        profile.lanes[0].name = "Ärea".to_owned();

        assert_eq!(
            canonical_lane_name(&profile, None, " äREA "),
            Err(DomainError::DuplicateLaneName("ärea".to_owned()))
        );
    }
}
