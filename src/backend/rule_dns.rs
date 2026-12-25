//! Asks for the names of routed sites only on the connection of their rule.
//!
//! The narrow exception to "never change the system's DNS": for a profile that
//! opted in, the names of its own site rules are added as route-only domains
//! to that connection in systemd-resolved's runtime state. No DNS server, file
//! or saved connection is ever written. A receipt, saved before each write,
//! names exactly what was added, and only that is taken back.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::privileged::{read_state_file, remove_state_file, write_state_file};
use super::{
    CompiledAction, FamilyExit, InterfaceIdentity, KernelPlan, MarkAwareRpfBackend,
    PrimaryDecision, PrivilegedError,
};
use crate::dns::links::{self, DnsLinks, LinkDnsError};
use crate::domain::{is_domain_name, LaneId, Profile, RuleAction};

/// systemd-resolved refuses a longer list as a whole.
const MAX_LINK_DOMAINS: usize = 256;

/// What the setting does right now. Present only while it is on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuleDnsStatus {
    /// Sites whose name may still be asked on another connection.
    pub uncovered: Vec<UncoveredSite>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncoveredSite {
    pub name: String,
    pub reason: UncoveredReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum UncoveredReason {
    /// systemd-resolved is missing, or programs do not ask it.
    NoResolver,
    ConnectionMissing,
    /// The connection has no DNS server to ask.
    NoServer,
    /// systemd-networkd owns the connection's DNS settings.
    ManagedElsewhere,
    /// Inside a domain that another connection declares, or a local name.
    LocalName,
    TooMany,
    Failed,
}

/// A site name and the interface that should be asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteName {
    pub name: String,
    pub identity: Option<InterfaceIdentity>,
}

/// systemd-resolved's per-connection runtime settings, limited to what this
/// feature may touch: no operation takes a DNS server.
pub trait LinkDnsBackend: Send {
    fn read(&mut self) -> Result<DnsLinks, LinkDnsError>;
    /// Whether programs on this computer ask systemd-resolved at all.
    fn in_use(&mut self) -> bool;
    fn is_default_route(&mut self, ifindex: u32) -> Result<bool, LinkDnsError>;
    /// Keeps the connection a default for names that no domain matches.
    fn keep_default_route(&mut self, ifindex: u32) -> Result<(), LinkDnsError>;
    /// Replaces the connection's `(name, route only)` list.
    fn set_domains(&mut self, ifindex: u32, domains: &[(String, bool)])
        -> Result<(), LinkDnsError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkNamesReceipt {
    pub identity: InterfaceIdentity,
    pub names: BTreeSet<String>,
}

pub trait RuleDnsStore: Send {
    fn load(&mut self) -> Result<Vec<LinkNamesReceipt>, PrivilegedError>;
    /// Durable when it returns; an empty list removes the file.
    fn save(&mut self, receipts: &[LinkNamesReceipt]) -> Result<(), PrivilegedError>;
}

/// The connection whose DNS answers for a rule: its own for a route, the
/// current primary for `Direct`. `None` leaves the name to the system.
pub(crate) fn rule_connection(action: &RuleAction, decision: &PrimaryDecision) -> Option<LaneId> {
    match action {
        RuleAction::Route(lane) => Some(lane.clone()),
        RuleAction::Direct => [&decision.effective.v4, &decision.effective.v6]
            .into_iter()
            .find_map(|exit| match exit {
                FamilyExit::Lane(lane) => Some(lane.clone()),
                FamilyExit::Blocked => None,
            }),
        RuleAction::Block => None,
    }
}

/// The names the authorized profile covers; a blocked site is left alone.
pub(crate) fn site_names(
    profile: &Profile,
    plan: &KernelPlan,
    decision: &PrimaryDecision,
) -> Vec<SiteName> {
    if !profile.routing.rule_dns {
        return vec![];
    }
    let mut names = Vec::new();
    for (name, rule) in profile.site_rules() {
        if rule.action == RuleAction::Block {
            continue;
        }
        // Where the traffic goes now, for example a backup. A rule that is
        // blocked or off for lack of its connection has no such mark.
        let marked = plan.rules.iter().find_map(|compiled| {
            let CompiledAction::Mark(mark) = compiled.action else {
                return None;
            };
            (compiled.id == rule.id)
                .then(|| plan.lanes.iter().find(|lane| lane.mark == mark))
                .flatten()
        });
        let lane = marked.or_else(|| {
            let id = rule_connection(&rule.action, decision)?;
            plan.lanes.iter().find(|lane| lane.id == id)
        });
        names.push(SiteName {
            name,
            identity: lane.and_then(|lane| lane.identity.clone()),
        });
    }
    names
}

pub(crate) struct RuleDns {
    links: Box<dyn LinkDnsBackend>,
    store: Box<dyn RuleDnsStore>,
}

impl RuleDns {
    pub fn new(links: impl LinkDnsBackend + 'static, store: impl RuleDnsStore + 'static) -> Self {
        Self {
            links: Box::new(links),
            store: Box::new(store),
        }
    }

    /// Whether something that RouteLane added is still in place.
    pub fn holds_names(&mut self) -> bool {
        self.store
            .load()
            .map_or(true, |receipts| !receipts.is_empty())
    }

    /// Makes the names on every connection exactly `sites` plus whatever
    /// others put there. Returns the sites that are not covered.
    pub fn reconcile(
        &mut self,
        sites: &[SiteName],
        identities: &mut dyn MarkAwareRpfBackend,
    ) -> Vec<UncoveredSite> {
        let all = |reason| {
            sites
                .iter()
                .map(|site| site.uncovered(reason))
                .collect::<Vec<_>>()
        };
        let mut receipts = match self.store.load() {
            Ok(receipts) => receipts,
            Err(error) => {
                eprintln!("routelane-helper could not read its DNS receipt: {error}");
                return all(UncoveredReason::Failed);
            }
        };
        if sites.is_empty() && receipts.is_empty() {
            return vec![];
        }
        let state = match self.links.read() {
            Ok(state) => state,
            Err(error) => return all(reason_for(&error)),
        };

        let mut uncovered = Vec::new();
        let mut changes = receipts
            .iter()
            .map(|receipt| LinkChange::new(&receipt.identity, &receipt.names, &state))
            .collect::<Vec<_>>();
        let in_use = sites.is_empty() || self.links.in_use();
        for site in sites {
            let refused = if in_use {
                refusal(site, &state, &receipts)
            } else {
                Some(UncoveredReason::NoResolver)
            };
            let identity = match (refused, &site.identity) {
                (None, Some(identity)) => identity,
                (reason, _) => {
                    let reason = reason.unwrap_or(UncoveredReason::ConnectionMissing);
                    uncovered.push(site.uncovered(reason));
                    continue;
                }
            };
            let position = changes
                .iter()
                .position(|change| change.identity == *identity)
                .unwrap_or_else(|| {
                    changes.push(LinkChange::new(identity, &BTreeSet::new(), &state));
                    changes.len() - 1
                });
            if !changes[position].want(&site.name) {
                uncovered.push(site.uncovered(UncoveredReason::TooMany));
            }
        }
        // A name that moves is on both connections for a moment, not on none.
        changes.sort_by_key(|change| change.wanted.is_subset(&change.present));

        for change in changes {
            if change.wanted == change.present {
                let names = change.wanted.clone();
                if record(&mut receipts, &change.identity, names) {
                    if let Err(error) = self.store.save(&receipts) {
                        eprintln!("routelane-helper could not save its DNS receipt: {error}");
                    }
                }
                continue;
            }
            if let Err(error) = self.write(&change, &mut receipts, identities) {
                eprintln!(
                    "routelane-helper could not set the names of {}: {error}",
                    change.identity.name
                );
                let reason = reason_for(&error);
                uncovered.extend(change.covered.iter().map(|name| UncoveredSite {
                    name: name.clone(),
                    reason,
                }));
            }
        }
        uncovered
    }

    fn write(
        &mut self,
        change: &LinkChange,
        receipts: &mut Vec<LinkNamesReceipt>,
        identities: &mut dyn MarkAwareRpfBackend,
    ) -> Result<(), LinkDnsError> {
        let ifindex = change.identity.ifindex;
        let failed = |error: PrivilegedError| LinkDnsError::Failed(error.to_string());
        if !identities
            .identity(&change.identity.name)
            .is_ok_and(|identity| identity == change.identity)
        {
            // The device is gone, and its settings went with it.
            record(receipts, &change.identity, BTreeSet::new());
            self.store.save(receipts).map_err(failed)?;
            return if change.covered.is_empty() {
                Ok(())
            } else {
                Err(LinkDnsError::Missing)
            };
        }
        let possible = change.present.union(&change.wanted).cloned().collect();
        record(receipts, &change.identity, possible);
        self.store.save(receipts).map_err(failed)?;

        let result = self.set_and_verify(change);
        match &result {
            Ok(()) => {
                record(receipts, &change.identity, change.wanted.clone());
                self.store.save(receipts).map_err(failed)?;
            }
            // Refused as a whole, so nothing of it was written.
            Err(LinkDnsError::Managed) => {
                record(receipts, &change.identity, change.present.clone());
                self.store.save(receipts).map_err(failed)?;
            }
            Err(_) => eprintln!("routelane-helper keeps the DNS receipt of interface {ifindex}"),
        }
        result
    }

    fn set_and_verify(&mut self, change: &LinkChange) -> Result<(), LinkDnsError> {
        let ifindex = change.identity.ifindex;
        // A route-only name silently ends an implicit default connection.
        if !change.wanted.is_empty() && self.links.is_default_route(ifindex)? {
            self.links.keep_default_route(ifindex)?;
        }
        let mut domains = change.foreign.clone();
        domains.extend(change.wanted.iter().map(|name| (name.clone(), true)));
        self.links.set_domains(ifindex, &domains)?;
        let state = self.links.read()?;
        let written = LinkChange::new(&change.identity, &change.wanted, &state);
        if written.present != change.wanted {
            return Err(LinkDnsError::Failed(
                "systemd-resolved did not keep the names".into(),
            ));
        }
        Ok(())
    }
}

/// For a backend that must not touch the computer's DNS settings.
pub(crate) fn without_resolver(sites: &[SiteName]) -> Vec<UncoveredSite> {
    sites
        .iter()
        .map(|site| site.uncovered(UncoveredReason::NoResolver))
        .collect()
}

/// systemd-resolved on the system bus. The helper calls it from its blocking
/// backend thread.
#[derive(Default)]
pub(crate) struct SystemLinkDns {
    connection: Option<zbus::Connection>,
}

impl SystemLinkDns {
    fn call<T>(
        &mut self,
        operation: impl AsyncFnOnce(&zbus::Connection) -> Result<T, LinkDnsError>,
    ) -> Result<T, LinkDnsError> {
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|error| LinkDnsError::Failed(error.to_string()))?;
        runtime.block_on(async {
            let connection = match self.connection.take() {
                Some(connection) => connection,
                None => links::connect().await?,
            };
            let result = operation(&connection).await;
            // After an unclear failure the next call connects again.
            if !matches!(result, Err(LinkDnsError::Failed(_))) {
                self.connection = Some(connection);
            }
            result
        })
    }
}

/// An interface index means the same to systemd-resolved only in its own
/// network namespace, the one the system started in.
fn shares_resolver_namespace() -> bool {
    use std::os::unix::fs::MetadataExt;
    let inode = |path| std::fs::metadata(path).map(|metadata| metadata.ino()).ok();
    inode("/proc/self/ns/net").is_some_and(|own| inode("/proc/1/ns/net") == Some(own))
}

impl LinkDnsBackend for SystemLinkDns {
    fn read(&mut self) -> Result<DnsLinks, LinkDnsError> {
        if !shares_resolver_namespace() {
            return Err(LinkDnsError::Unavailable);
        }
        self.call(async |connection| links::read(connection).await)
    }
    fn in_use(&mut self) -> bool {
        links::programs_use_local_resolver()
    }
    fn is_default_route(&mut self, ifindex: u32) -> Result<bool, LinkDnsError> {
        self.call(async |connection| links::is_default_route(connection, ifindex).await)
    }
    fn keep_default_route(&mut self, ifindex: u32) -> Result<(), LinkDnsError> {
        self.call(async |connection| links::keep_default_route(connection, ifindex).await)
    }
    fn set_domains(
        &mut self,
        ifindex: u32,
        domains: &[(String, bool)],
    ) -> Result<(), LinkDnsError> {
        self.call(async |connection| links::set_domains(connection, ifindex, domains).await)
    }
}

/// The receipt beside the helper's kernel journal, apart from it: names are
/// checked and taken back independently of a kernel transaction.
pub(crate) struct FileRuleDnsStore {
    directory: PathBuf,
}

impl FileRuleDnsStore {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    fn path(&self) -> PathBuf {
        self.directory.join("rule-dns.json")
    }
}

impl RuleDnsStore for FileRuleDnsStore {
    fn load(&mut self) -> Result<Vec<LinkNamesReceipt>, PrivilegedError> {
        match read_state_file(&self.directory, &self.path())? {
            Some(json) => serde_json::from_slice(&json)
                .map_err(|error| PrivilegedError::new(format!("decode DNS receipt: {error}"))),
            None => Ok(vec![]),
        }
    }

    fn save(&mut self, receipts: &[LinkNamesReceipt]) -> Result<(), PrivilegedError> {
        if receipts.is_empty() {
            return remove_state_file(&self.directory, &self.path());
        }
        let json = serde_json::to_vec(receipts)
            .map_err(|error| PrivilegedError::new(format!("encode DNS receipt: {error}")))?;
        write_state_file(&self.directory, &self.path(), &json)
    }
}

/// One connection: what others put there, what RouteLane did, what it wants.
struct LinkChange {
    identity: InterfaceIdentity,
    foreign: Vec<(String, bool)>,
    present: BTreeSet<String>,
    wanted: BTreeSet<String>,
    /// Sites of this connection, including names that others already added.
    covered: BTreeSet<String>,
}

impl LinkChange {
    fn new(identity: &InterfaceIdentity, ours: &BTreeSet<String>, state: &DnsLinks) -> Self {
        let mut foreign = Vec::new();
        let mut present = BTreeSet::new();
        for domain in &state.domains {
            if domain.ifindex != identity.ifindex {
                continue;
            }
            if domain.route_only && ours.contains(&domain.name) {
                present.insert(domain.name.clone());
            } else {
                foreign.push((domain.name.clone(), domain.route_only));
            }
        }
        Self {
            identity: identity.clone(),
            foreign,
            present,
            wanted: BTreeSet::new(),
            covered: BTreeSet::new(),
        }
    }

    /// False when the connection has no room for the name.
    fn want(&mut self, name: &str) -> bool {
        let foreign = self
            .foreign
            .iter()
            .any(|(domain, _)| domain.trim_end_matches('.').eq_ignore_ascii_case(name));
        if !foreign {
            if self.foreign.len() + self.wanted.len() >= MAX_LINK_DOMAINS {
                return false;
            }
            self.wanted.insert(name.to_owned());
        }
        self.covered.insert(name.to_owned())
    }
}

impl SiteName {
    fn uncovered(&self, reason: UncoveredReason) -> UncoveredSite {
        UncoveredSite {
            name: self.name.clone(),
            reason,
        }
    }
}

fn reason_for(error: &LinkDnsError) -> UncoveredReason {
    match error {
        LinkDnsError::Unavailable => UncoveredReason::NoResolver,
        LinkDnsError::Managed => UncoveredReason::ManagedElsewhere,
        LinkDnsError::Missing => UncoveredReason::ConnectionMissing,
        LinkDnsError::Failed(_) => UncoveredReason::Failed,
    }
}

fn refusal(
    site: &SiteName,
    state: &DnsLinks,
    receipts: &[LinkNamesReceipt],
) -> Option<UncoveredReason> {
    let Some(identity) = &site.identity else {
        return Some(UncoveredReason::ConnectionMissing);
    };
    if !is_domain_name(&site.name) || !site.name.contains('.') || site.name.ends_with(".local") {
        return Some(UncoveredReason::LocalName);
    }
    let mut others = state.clone();
    others.domains.retain(|domain| {
        !(domain.route_only
            && receipts.iter().any(|receipt| {
                receipt.identity.ifindex == domain.ifindex && receipt.names.contains(&domain.name)
            }))
    });
    if others.belongs_elsewhere(&site.name, identity.ifindex) {
        return Some(UncoveredReason::LocalName);
    }
    (!state.servers.contains(&identity.ifindex)).then_some(UncoveredReason::NoServer)
}

/// Whether the receipt of `identity` changed.
fn record(
    receipts: &mut Vec<LinkNamesReceipt>,
    identity: &InterfaceIdentity,
    names: BTreeSet<String>,
) -> bool {
    let before = receipts.clone();
    receipts.retain(|receipt| receipt.identity != *identity);
    if !names.is_empty() {
        receipts.push(LinkNamesReceipt {
            identity: identity.clone(),
            names,
        });
    }
    receipts.sort_by_key(|receipt| receipt.identity.ifindex);
    *receipts != before
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::dns::links::DnsDomain;

    /// systemd-resolved as far as this feature can see it.
    #[derive(Debug, Default)]
    pub(crate) struct FakeResolved {
        pub links: DnsLinks,
        /// Connections with an explicit default-route setting.
        pub explicit_default: BTreeMap<u32, bool>,
        pub not_in_use: bool,
        pub down: bool,
        pub managed: BTreeSet<u32>,
        pub broken: BTreeSet<u32>,
        pub receipts: Vec<LinkNamesReceipt>,
        pub store_fails: bool,
        pub log: Vec<String>,
    }

    impl FakeResolved {
        pub fn default_route(&self, ifindex: u32) -> bool {
            self.explicit_default
                .get(&ifindex)
                .copied()
                .unwrap_or_else(|| {
                    !self
                        .links
                        .domains
                        .iter()
                        .any(|domain| domain.ifindex == ifindex && domain.route_only)
                })
        }

        pub fn add(&mut self, ifindex: u32, name: &str, route_only: bool) {
            self.links.domains.push(DnsDomain {
                ifindex,
                name: name.into(),
                route_only,
            });
        }

        pub fn names(&self, ifindex: u32) -> Vec<String> {
            self.links
                .domains
                .iter()
                .filter(|domain| domain.ifindex == ifindex)
                .map(|domain| {
                    format!(
                        "{}{}",
                        if domain.route_only { "~" } else { "" },
                        domain.name
                    )
                })
                .collect()
        }
    }

    #[derive(Clone, Default)]
    pub(crate) struct SharedResolved(pub Arc<Mutex<FakeResolved>>);

    impl SharedResolved {
        pub fn with_servers(servers: &[u32]) -> Self {
            let shared = Self::default();
            shared.0.lock().unwrap().links.servers = servers.iter().copied().collect();
            shared
        }

        pub fn rule_dns(&self) -> RuleDns {
            RuleDns::new(self.clone(), self.clone())
        }
    }

    impl LinkDnsBackend for SharedResolved {
        fn read(&mut self) -> Result<DnsLinks, LinkDnsError> {
            let state = self.0.lock().unwrap();
            if state.down {
                return Err(LinkDnsError::Unavailable);
            }
            Ok(state.links.clone())
        }
        fn in_use(&mut self) -> bool {
            !self.0.lock().unwrap().not_in_use
        }
        fn is_default_route(&mut self, ifindex: u32) -> Result<bool, LinkDnsError> {
            Ok(self.0.lock().unwrap().default_route(ifindex))
        }
        fn keep_default_route(&mut self, ifindex: u32) -> Result<(), LinkDnsError> {
            let mut state = self.0.lock().unwrap();
            if state.managed.contains(&ifindex) {
                return Err(LinkDnsError::Managed);
            }
            state.explicit_default.insert(ifindex, true);
            Ok(())
        }
        fn set_domains(
            &mut self,
            ifindex: u32,
            domains: &[(String, bool)],
        ) -> Result<(), LinkDnsError> {
            let mut state = self.0.lock().unwrap();
            if state.managed.contains(&ifindex) {
                return Err(LinkDnsError::Managed);
            }
            if state.broken.contains(&ifindex) {
                return Err(LinkDnsError::Failed("broken".into()));
            }
            state.links.domains.retain(|d| d.ifindex != ifindex);
            for (name, route_only) in domains {
                state.add(ifindex, name, *route_only);
            }
            state.log.push(format!("set {ifindex}"));
            Ok(())
        }
    }

    impl RuleDnsStore for SharedResolved {
        fn load(&mut self) -> Result<Vec<LinkNamesReceipt>, PrivilegedError> {
            Ok(self.0.lock().unwrap().receipts.clone())
        }
        fn save(&mut self, receipts: &[LinkNamesReceipt]) -> Result<(), PrivilegedError> {
            let mut state = self.0.lock().unwrap();
            if state.store_fails {
                return Err(PrivilegedError::new("read-only"));
            }
            state.receipts = receipts.to_vec();
            state.log.push("save".into());
            Ok(())
        }
    }

    /// Interfaces by name, as `ip link` reports them now.
    struct Interfaces(Vec<InterfaceIdentity>);

    impl MarkAwareRpfBackend for Interfaces {
        fn identity(&mut self, name: &str) -> Result<InterfaceIdentity, PrivilegedError> {
            self.0
                .iter()
                .find(|identity| identity.name == name)
                .cloned()
                .ok_or_else(|| PrivilegedError::new("interface no longer exists"))
        }
        fn rp_filter(&mut self, _: &str) -> Result<u8, PrivilegedError> {
            unreachable!()
        }
        fn src_valid_mark(&mut self, _: &str) -> Result<u8, PrivilegedError> {
            unreachable!()
        }
        fn set_src_valid_mark(
            &mut self,
            _: &InterfaceIdentity,
            _: u8,
        ) -> Result<(), PrivilegedError> {
            unreachable!()
        }
    }

    fn link(ifindex: u32) -> InterfaceIdentity {
        InterfaceIdentity {
            ifindex,
            name: format!("if{ifindex}"),
            kind: "ether".into(),
            hardware_address: None,
        }
    }

    fn interfaces() -> Interfaces {
        Interfaces(vec![link(2), link(3)])
    }

    fn site(name: &str, ifindex: u32) -> SiteName {
        SiteName {
            name: name.into(),
            identity: Some(link(ifindex)),
        }
    }

    fn uncovered(name: &str, reason: UncoveredReason) -> Vec<UncoveredSite> {
        vec![UncoveredSite {
            name: name.into(),
            reason,
        }]
    }

    #[test]
    fn names_join_a_connection_and_only_they_leave_it() {
        let resolved = SharedResolved::with_servers(&[2, 3]);
        {
            let mut state = resolved.0.lock().unwrap();
            state.add(3, "home.example", false);
            state.add(3, "already.example", true);
        }
        let mut dns = resolved.rule_dns();
        let sites = [site("site.example", 3), site("already.example", 3)];
        assert_eq!(dns.reconcile(&sites, &mut interfaces()), vec![]);
        {
            let state = resolved.0.lock().unwrap();
            assert_eq!(
                state.names(3),
                ["home.example", "~already.example", "~site.example"]
            );
            assert_eq!(state.names(2), Vec::<String>::new());
            // Journaled before the write.
            assert_eq!(state.log.first().map(String::as_str), Some("save"));
            // The connection had a route-only name already, so it was no
            // default connection before and must not become one.
            assert!(!state.default_route(3));
        }
        // Nothing changed: nothing is written.
        resolved.0.lock().unwrap().log.clear();
        assert_eq!(dns.reconcile(&sites, &mut interfaces()), vec![]);
        assert_eq!(resolved.0.lock().unwrap().log, Vec::<String>::new());

        // Added by someone else meanwhile.
        resolved.0.lock().unwrap().add(3, "vpn.example", true);
        // A new process knows only the receipt.
        assert_eq!(
            resolved.rule_dns().reconcile(&[], &mut interfaces()),
            vec![]
        );
        let state = resolved.0.lock().unwrap();
        assert_eq!(
            state.names(3),
            ["home.example", "~already.example", "~vpn.example"]
        );
        assert!(state.receipts.is_empty());
    }

    /// Without this, names that no rule covers would lose this connection's
    /// DNS, and all DNS once the other connection is gone.
    #[test]
    fn a_default_connection_stays_a_default_connection() {
        let resolved = SharedResolved::with_servers(&[3]);
        assert!(resolved.0.lock().unwrap().default_route(3));
        resolved
            .rule_dns()
            .reconcile(&[site("site.example", 3)], &mut interfaces());
        let state = resolved.0.lock().unwrap();
        assert_eq!(state.names(3), ["~site.example"]);
        assert!(state.default_route(3));
    }

    #[test]
    fn lost_names_are_added_again() {
        let resolved = SharedResolved::with_servers(&[3]);
        let mut dns = resolved.rule_dns();
        let sites = [site("site.example", 3)];
        dns.reconcile(&sites, &mut interfaces());
        {
            // What NetworkManager does when it writes its own settings.
            let mut state = resolved.0.lock().unwrap();
            state.links.domains.clear();
            state.explicit_default.clear();
            state.add(3, "new.example", false);
        }
        assert_eq!(dns.reconcile(&sites, &mut interfaces()), vec![]);
        let state = resolved.0.lock().unwrap();
        assert_eq!(state.names(3), ["new.example", "~site.example"]);
        assert!(state.default_route(3));
    }

    #[test]
    fn a_moved_name_is_added_before_it_is_removed() {
        let resolved = SharedResolved::with_servers(&[2, 3]);
        let mut dns = resolved.rule_dns();
        for (from, to) in [(2, 3), (3, 2)] {
            dns.reconcile(&[site("site.example", from)], &mut interfaces());
            resolved.0.lock().unwrap().log.clear();
            dns.reconcile(&[site("site.example", to)], &mut interfaces());
            let state = resolved.0.lock().unwrap();
            assert_eq!(state.names(to), ["~site.example"]);
            assert!(state.names(from).is_empty());
            let writes: Vec<_> = state.log.iter().filter(|l| l.starts_with("set")).collect();
            assert_eq!(writes, [&format!("set {to}"), &format!("set {from}")]);
        }
    }

    #[test]
    fn an_uncovered_site_is_reported_with_its_reason() {
        use UncoveredReason::*;
        type Setup = fn(&mut FakeResolved);
        let cases: [(&str, u32, Setup, UncoveredReason); 9] = [
            ("site.example", 3, |s| s.down = true, NoResolver),
            ("site.example", 3, |s| s.not_in_use = true, NoResolver),
            ("site.example", 9, |_| (), ConnectionMissing),
            ("site.example", 2, |_| (), NoServer),
            (
                "wiki.corp.example",
                3,
                |s| s.add(2, "corp.example", false),
                LocalName,
            ),
            ("printer", 3, |_| (), LocalName),
            ("nas.local", 3, |_| (), LocalName),
            (
                "site.example",
                3,
                |s| s.managed = [3].into(),
                ManagedElsewhere,
            ),
            ("site.example", 3, |s| s.broken = [3].into(), Failed),
        ];
        for (name, ifindex, setup, reason) in cases {
            let resolved = SharedResolved::with_servers(&[3, 9]);
            setup(&mut resolved.0.lock().unwrap());
            let result = resolved
                .rule_dns()
                .reconcile(&[site(name, ifindex)], &mut interfaces());
            assert_eq!(result, uncovered(name, reason), "{name} {reason:?}");
            assert!(resolved.0.lock().unwrap().names(3).is_empty(), "{reason:?}");
        }
        let absent = SiteName {
            name: "site.example".into(),
            identity: None,
        };
        assert_eq!(
            SharedResolved::with_servers(&[3])
                .rule_dns()
                .reconcile(&[absent], &mut interfaces()),
            uncovered("site.example", ConnectionMissing)
        );
    }

    #[test]
    fn nothing_is_written_without_a_receipt() {
        let resolved = SharedResolved::with_servers(&[3]);
        resolved.0.lock().unwrap().store_fails = true;
        assert_eq!(
            resolved
                .rule_dns()
                .reconcile(&[site("site.example", 3)], &mut interfaces()),
            uncovered("site.example", UncoveredReason::Failed)
        );
        assert!(resolved.0.lock().unwrap().names(3).is_empty());
    }

    /// Another device under the same name or index is never written, and a
    /// receipt for a device that is gone ends with it.
    #[test]
    fn a_replaced_interface_is_not_touched() {
        let resolved = SharedResolved::with_servers(&[3]);
        resolved
            .rule_dns()
            .reconcile(&[site("site.example", 3)], &mut interfaces());
        let mut replaced = link(3);
        replaced.hardware_address = Some("02:00:00:00:00:03".into());
        resolved.0.lock().unwrap().log.clear();
        assert_eq!(
            resolved
                .rule_dns()
                .reconcile(&[], &mut Interfaces(vec![replaced])),
            vec![]
        );
        let state = resolved.0.lock().unwrap();
        assert!(!state.log.iter().any(|line| line.starts_with("set")));
        assert!(state.receipts.is_empty());
    }

    #[test]
    fn a_full_connection_covers_what_fits() {
        let resolved = SharedResolved::with_servers(&[3]);
        let sites = (0..MAX_LINK_DOMAINS + 1)
            .map(|n| site(&format!("s{n:03}.example"), 3))
            .collect::<Vec<_>>();
        assert_eq!(
            resolved.rule_dns().reconcile(&sites, &mut interfaces()),
            uncovered("s256.example", UncoveredReason::TooMany)
        );
        assert_eq!(resolved.0.lock().unwrap().names(3).len(), MAX_LINK_DOMAINS);
    }
}
