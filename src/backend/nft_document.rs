//! One semantic policy for helper JSON and human-readable nft batches.
//! This module only describes RouteLane's table; it performs no system writes.
use ipnet::IpNet;
use serde_json::{json, Value};

use crate::domain::UnmatchedTraffic;

use super::{
    CompiledAction, CompiledRule, CompiledTarget, FamilyExit, IpFamily, KernelPlan,
    LaneAvailability, LanePlan, MARK_BASE, MARK_MAX,
};

pub(super) const POLICY_SEAL_PREFIX: &str = "rules_v2_";

fn is_ifindex_match(expression: &Value) -> bool {
    matches!(
        expression["match"]["left"]["meta"]["key"].as_str(),
        Some("iif" | "oif")
    )
}

pub(super) fn has_symbolic_ifindices(document: &Value) -> bool {
    document
        .get("nftables")
        .and_then(Value::as_array)
        .is_some_and(|objects| {
            objects
                .iter()
                .filter_map(|o| o["rule"]["expr"].as_array())
                .flatten()
                .any(|expr| is_ifindex_match(expr) && expr["match"]["right"].is_string())
        })
}

/// Resolve ONLY ifindex-typed operands, never name predicates or other symbols.
/// nft 1.0.9 prints these as a name if the index exists, or a decimal string.
/// Numeric-only device names make that representation ambiguous (including 0).
pub(super) fn resolve_dump_ifindices(
    document: &mut Value,
    identities: &std::collections::BTreeMap<String, super::InterfaceIdentity>,
) -> Result<(), super::RunnerError> {
    if identities
        .keys()
        .any(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(super::RunnerError::new("numeric-only interface names make exact nft ifindex ownership proof ambiguous; no network resources were adopted"));
    }
    let objects = document
        .get_mut("nftables")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            super::RunnerError::new("invalid nftables document for interface identity proof")
        })?;
    for object in objects {
        let Some(expressions) = object
            .get_mut("rule")
            .and_then(|r| r.get_mut("expr"))
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for expression in expressions {
            if !is_ifindex_match(expression) {
                continue;
            }
            let operand = &expression["match"]["right"];
            let index = if let Some(name) = operand.as_str() {
                if !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) {
                    name.parse::<u32>().ok()
                } else {
                    identities.get(name).map(|i| i.ifindex)
                }
            } else {
                operand.as_u64().and_then(|n| u32::try_from(n).ok())
            };
            let index = index.filter(|i| *i <= i32::MAX as u32).ok_or_else(|| {
                super::RunnerError::new(
                    "nft ifindex operand cannot be bound to the stable observed interface snapshot",
                )
            })?;
            expression["match"]["right"] = json!(index);
        }
    }
    Ok(())
}

pub(super) fn normalize_nft_document(value: &mut Value) {
    // nft 1.0.2 lists each chain followed by its rules, newer nft all chains
    // first. Neither placement has meaning; rule order within a chain does,
    // and a stable partition keeps it.
    if let Some(objects) = value.get_mut("nftables").and_then(Value::as_array_mut) {
        let (mut ordered, rules): (Vec<Value>, Vec<Value>) = std::mem::take(objects)
            .into_iter()
            .partition(|object| object.get("rule").is_none());
        ordered.extend(rules);
        *objects = ordered;
    }
    match value {
        Value::Object(object) => {
            object.remove("metainfo");
            object.remove("handle");
            if object.get("counter").is_some_and(|counter| {
                counter
                    .as_object()
                    .is_some_and(|c| c.contains_key("packets") || c.contains_key("bytes"))
            }) {
                object.insert("counter".to_owned(), Value::Null);
            }
            for nested in object.values_mut() {
                normalize_nft_document(nested);
            }
        }
        Value::Array(values) => {
            for nested in values {
                normalize_nft_document(nested);
            }
        }
        _ => {}
    }
}

fn content_seal(document: &Value) -> String {
    let objects = document["nftables"]
        .as_array()
        .expect("internal nft document");
    let mut payload = json!({"nftables": objects.iter().filter(|object| {
        !object.as_object().is_some_and(|o|o.is_empty()) && object.get("metainfo").is_none()
            && object["chain"]["name"] != "guard" && object["rule"]["chain"] != "guard"
            && !object["chain"]["name"].as_str().is_some_and(|n|n.starts_with(POLICY_SEAL_PREFIX))
    }).cloned().collect::<Vec<_>>()});
    normalize_nft_document(&mut payload);
    blake3::hash(&serde_json::to_vec(&payload).expect("encode canonical nft policy"))
        .to_hex()
        .to_string()
}

pub(super) fn has_valid_policy_seal(document: &Value) -> bool {
    let Some(objects) = document.get("nftables").and_then(Value::as_array) else {
        return false;
    };
    let seals = objects
        .iter()
        .filter_map(|o| o["chain"]["name"].as_str())
        .filter_map(|n| n.strip_prefix(POLICY_SEAL_PREFIX))
        .collect::<Vec<_>>();
    seals.len() == 1 && seals[0] == content_seal(document)
}

struct Chain {
    object: Value,
    rules: Vec<Value>,
}

impl Chain {
    fn regular(name: &str) -> Self {
        Self {
            object: json!({"chain":{"family":"inet","table":"routelane","name":name}}),
            rules: vec![],
        }
    }
    fn base(name: &str, kind: &str, hook: &str, priority: i32) -> Self {
        Self {
            object: json!({"chain":{"family":"inet","table":"routelane","name":name,
            "type":kind,"hook":hook,"prio":priority,"policy":"accept"}}),
            rules: vec![],
        }
    }
    fn rule(&mut self, expr: Vec<Value>) {
        self.rules
            .push(json!({"rule":{"family":"inet","table":"routelane",
            "chain":self.object["chain"]["name"],"expr":expr}}));
    }
}

fn meta(key: &str) -> Value {
    json!({"meta":{"key":key}})
}
fn ct(key: &str) -> Value {
    json!({"ct":{"key":key}})
}
fn matches(left: Value, op: &str, right: Value) -> Value {
    json!({"match":{"left":left,"op":op,"right":right}})
}
fn equal(left: Value, right: impl Into<Value>) -> Value {
    matches(left, "==", right.into())
}
fn family(f: IpFamily) -> Value {
    equal(
        meta("nfproto"),
        if f == IpFamily::V4 { "ipv4" } else { "ipv6" },
    )
}
fn protocol(f: IpFamily) -> &'static str {
    if f == IpFamily::V4 {
        "ip"
    } else {
        "ip6"
    }
}
fn suffix(f: IpFamily) -> &'static str {
    if f == IpFamily::V4 {
        "4"
    } else {
        "6"
    }
}
fn payload(protocol: &str, field: &str) -> Value {
    json!({"payload":{"protocol":protocol,"field":field}})
}
fn mangle(key: Value, value: Value) -> Value {
    json!({"mangle":{"key":key,"value":value}})
}
fn ret() -> Value {
    json!({"return":null})
}
fn reject(f: Option<IpFamily>) -> Value {
    let kind = match f {
        Some(IpFamily::V4) => "icmp",
        Some(IpFamily::V6) => "icmpv6",
        None => "icmpx",
    };
    json!({"reject":{"type":kind,"expr":"port-unreachable"}})
}
fn goto(name: &str) -> Value {
    json!({"goto":{"target":name}})
}
fn owned(key: Value) -> Vec<Value> {
    vec![equal(key, json!({"range":[MARK_BASE,MARK_MAX]}))]
}
fn network(n: &IpNet) -> Value {
    if n.prefix_len() == if n.addr().is_ipv4() { 32 } else { 128 } {
        json!(n.addr().to_string())
    } else {
        json!({"prefix":{"addr":n.network().to_string(),"len":n.prefix_len()}})
    }
}
fn destination(n: &IpNet) -> Value {
    equal(
        payload(if n.addr().is_ipv4() { "ip" } else { "ip6" }, "daddr"),
        network(n),
    )
}
pub(super) fn ready(lane: &LanePlan, f: IpFamily) -> bool {
    lane.availability == LaneAvailability::Available
        && lane.identity.as_ref().is_some_and(|identity| {
            identity.ifindex > 0
                && identity.ifindex <= i32::MAX as u32
                && identity.name == lane.interface
        })
        && match f {
            IpFamily::V4 => lane.route_v4.is_some() && !lane.source_v4.is_empty(),
            IpFamily::V6 => lane.route_v6.is_some() && !lane.source_v6.is_empty(),
        }
}
fn selection_name(f: IpFamily, mark: u32) -> String {
    format!("select{}_{mark:08x}", suffix(f))
}
fn restore_name(f: IpFamily) -> String {
    format!("restore{}", suffix(f))
}

pub(super) fn state_chain_name(plan: &KernelPlan) -> String {
    marker_name("state", plan)
}
pub(super) fn transaction_chain_name(plan: &KernelPlan) -> String {
    marker_name("transaction", plan)
}
fn marker_name(kind: &str, plan: &KernelPlan) -> String {
    let encoded = serde_json::to_vec(&plan.content_hash()).expect("encode policy hash");
    format!(
        "{kind}_g{}_{:.16}",
        plan.generation,
        blake3::hash(&encoded).to_hex()
    )
}

/// Preserve only host-local and on-link control traffic before explicit policy.
fn controls(chain: &mut Chain, networks: &[IpNet]) {
    chain.rule(vec![equal(meta("oifname"), "lo"), ret()]);
    chain.rule(vec![
        equal(json!({"fib":{"result":"type","flags":["daddr"]}}), "local"),
        ret(),
    ]);
    chain.rule(vec![
        equal(payload("udp", "sport"), 68),
        equal(payload("udp", "dport"), 67),
        equal(payload("ip", "daddr"), "255.255.255.255"),
        ret(),
    ]);
    for subnet in networks.iter().filter(|n| n.addr().is_ipv4()) {
        chain.rule(vec![
            equal(payload("udp", "sport"), 68),
            equal(payload("udp", "dport"), 67),
            destination(subnet),
            ret(),
        ]);
    }
    for subnet in ["224.0.0.0/24", "ff02::/16"] {
        chain.rule(vec![
            destination(&subnet.parse().expect("constant multicast prefix")),
            ret(),
        ]);
    }
    // RFC 4861 ND is link-local control even when its unicast destination is a
    // global on-link address. A hop limit of 255 keeps this exemption narrow.
    chain.rule(vec![equal(payload("ip6","hoplimit"),255),equal(payload("icmpv6","type"),
            json!({"set":["nd-router-solicit","nd-router-advert","nd-neighbor-solicit","nd-neighbor-advert","nd-redirect"]})),ret()]);
    chain.rule(vec![
        equal(payload("udp", "sport"), 546),
        equal(payload("udp", "dport"), 547),
        destination(&"fe80::/10".parse().expect("constant link-local prefix")),
        ret(),
    ]);
}

const QUOTA_STOP: &str = "quota_stop";

/// Drops what leaves by a stopped connection, whoever sent it: open transfers,
/// unmanaged and forwarded traffic too. A `return` goes back to the caller's
/// own guards, so an exemption opens nothing else.
fn quota_stop(plan: &KernelPlan) -> Chain {
    let mut chain = Chain::regular(QUOTA_STOP);
    controls(&mut chain, &[]);
    for stopped in &plan.stopped {
        let leaving = equal(meta("oifname"), stopped.interface.clone());
        for local in &stopped.local_networks {
            chain.rule(vec![leaving.clone(), destination(local), ret()]);
        }
        chain.rule(vec![leaving, json!({"counter":null}), json!({"drop":null})]);
    }
    chain
}

fn preserve_unmanaged_sessions(chain: &mut Chain) {
    chain.rule(vec![
        equal(ct("mark"), 0),
        equal(ct("state"), json!({"set":["established","related"]})),
        ret(),
    ]);
    chain.rule(vec![
        equal(ct("mark"), 0),
        equal(ct("direction"), "reply"),
        ret(),
    ]);
}

fn source_proof(plan: &KernelPlan, f: IpFamily) -> Option<Value> {
    let mut addresses = plan
        .local_addresses
        .iter()
        .copied()
        .filter(|a| a.is_ipv4() == (f == IpFamily::V4))
        .collect::<Vec<_>>();
    addresses.sort();
    addresses.dedup();
    if addresses.is_empty() {
        return None;
    }
    let addresses = addresses
        .into_iter()
        .map(|a| a.to_string())
        .collect::<Vec<_>>();
    let right = if addresses.len() == 1 {
        json!(addresses[0])
    } else {
        json!({"set":addresses})
    };
    // nft 1.0.9 canonical dump spells the family in the CT key, not a separate
    // family attribute. Use its round-trippable representation.
    Some(equal(
        json!({"ct":{"key":format!("{} saddr",protocol(f)),"dir":"original"}}),
        right,
    ))
}

pub(super) fn primary_mark(plan: &KernelPlan, f: IpFamily) -> Option<u32> {
    let exit = if f == IpFamily::V4 {
        &plan.primary.effective.v4
    } else {
        &plan.primary.effective.v6
    };
    match exit {
        FamilyExit::Lane(id) => plan
            .lanes
            .iter()
            .find(|l| &l.id == id && ready(l, f))
            .map(|l| l.mark),
        FamilyExit::Blocked => None,
    }
}

/// The match part of an explicit rule. The explicit verdict and the
/// transaction guard both build on it, so they cannot disagree on scope.
fn rule_predicates(rule: &CompiledRule) -> Vec<Value> {
    // IP payload predicates already encode their family. nft removes a
    // redundant nfproto dependency when dumping them; emit the canonical form.
    let mut expr = if matches!(rule.target, CompiledTarget::Network(_)) {
        vec![]
    } else {
        vec![family(rule.family)]
    };
    match &rule.target {
        CompiledTarget::Any => {}
        CompiledTarget::Network(n) => expr.push(destination(n)),
        CompiledTarget::Cgroup(path) => expr.push(equal(
            json!({"socket":{"key":"cgroupv2","level":2}}),
            path.clone(),
        )),
    }
    expr
}

/// The lane mark an explicit rule steers to, or `None` when it rejects.
pub(super) fn rule_mark(plan: &KernelPlan, rule: &CompiledRule) -> Option<u32> {
    let mark = match rule.action {
        CompiledAction::Mark(m) => Some(m),
        CompiledAction::Direct => primary_mark(plan, rule.family),
        CompiledAction::Block => None,
    };
    mark.filter(|m| plan.lanes.iter().any(|l| l.mark == *m))
}

pub(super) fn explicit_rule(plan: &KernelPlan, rule: &CompiledRule) -> Vec<Value> {
    let mut expr = rule_predicates(rule);
    expr.push(json!({"counter":null}));
    expr.push(match rule_mark(plan, rule) {
        Some(m) => goto(&selection_name(rule.family, m)),
        None => reject(Some(rule.family)),
    });
    expr
}

/// Selective mode: a matched Route/Direct rule cannot claim a packet that
/// another tool already marked. Reject that match without touching the mark;
/// unmatched foreign-marked traffic is left alone.
fn foreign_mark_conflicts(plan: &KernelPlan, rule: &CompiledRule) -> Vec<Vec<Value>> {
    if rule_mark(plan, rule).is_none() {
        return vec![];
    }
    [meta("mark"), ct("mark")]
        .into_iter()
        .map(|key| {
            let mut expr = rule_predicates(rule);
            expr.push(matches(key.clone(), "!=", json!(0)));
            expr.push(matches(key, "!=", json!({"range":[MARK_BASE,MARK_MAX]})));
            expr.push(reject(Some(rule.family)));
            expr
        })
        .collect()
}

pub fn render_nft_document(
    active: Option<&KernelPlan>,
    pending: Option<&KernelPlan>,
    guard: bool,
) -> Value {
    let scope: Vec<&KernelPlan> = active.into_iter().chain(pending).collect();
    render(active, pending, guard.then_some(&scope))
}

/// The activated phase of a transition: `next`'s verdicts are live while the
/// temporary guard still holds back the managed scope of both `next` and the
/// generation it replaces, so a rollback cannot follow a leak of that scope.
pub fn render_activated_nft_document(next: &KernelPlan, replaced: Option<&KernelPlan>) -> Value {
    let scope: Vec<&KernelPlan> = replaced.into_iter().chain([next]).collect();
    render(Some(next), None, Some(&scope))
}

/// A rollback's interim document: only the temporary guard, holding back the
/// managed scope of the generation being restored while its policy rules and
/// routes are rebuilt. Unmanaged traffic keeps flowing; nothing is marked.
pub fn render_restore_guard_document(previous: &KernelPlan) -> Value {
    let scope = vec![previous];
    render(None, None, Some(&scope))
}

/// `guard` is the set of plans whose managed scope the temporary guard
/// holds back; `None` renders no guard chain.
fn render(
    active: Option<&KernelPlan>,
    pending: Option<&KernelPlan>,
    guard: Option<&Vec<&KernelPlan>>,
) -> Value {
    let mut chains = Vec::new();
    if let Some(p) = active {
        chains.push(Chain::regular(&state_chain_name(p)));
    }
    if let Some(p) = pending {
        chains.push(Chain::regular(&transaction_chain_name(p)));
    }
    if let Some(plan) = active {
        for f in [IpFamily::V4, IpFamily::V6] {
            let mut restore = Chain::regular(&restore_name(f));
            for lane in plan.lanes.iter().filter(|l| ready(l, f)) {
                restore.rule(vec![
                    equal(ct("mark"), lane.mark),
                    mangle(meta("mark"), ct("mark")),
                    ret(),
                ]);
            }
            restore.rule(vec![reject(None)]);
            chains.push(restore);
            for lane in &plan.lanes {
                let mut select = Chain::regular(&selection_name(f, lane.mark));
                select.rule(vec![
                    matches(ct("mark"), "!=", json!(0)),
                    goto(&restore_name(f)),
                ]);
                preserve_unmanaged_sessions(&mut select);
                if ready(lane, f) {
                    select.rule(vec![
                        matches(ct("state"), "in", json!("new")),
                        equal(ct("direction"), "original"),
                        mangle(meta("mark"), json!(lane.mark)),
                        mangle(ct("mark"), meta("mark")),
                        ret(),
                    ]);
                }
                select.rule(vec![reject(None)]);
                chains.push(select);
            }
        }
        let mut output = Chain::base("output", "route", "output", -150);
        controls(&mut output, &plan.local_networks);
        let selective = plan.unmatched_traffic == UnmatchedTraffic::PreserveSystem;
        if !selective {
            // Never erase VPN/foreign policy marks. Fail explicitly rather than
            // silently presenting those packets as RouteLane-managed internet.
            for key in [meta("mark"), ct("mark")] {
                output.rule(vec![
                    matches(key.clone(), "!=", json!(0)),
                    matches(key.clone(), "<", json!(MARK_BASE)),
                    reject(None),
                ]);
                output.rule(vec![matches(key, ">", json!(MARK_MAX)), reject(None)]);
            }
        }
        for rule in &plan.rules {
            if selective {
                for conflict in foreign_mark_conflicts(plan, rule) {
                    output.rule(conflict);
                }
            }
            output.rule(explicit_rule(plan, rule));
        }
        for f in [IpFamily::V4, IpFamily::V6] {
            let mut expr = vec![family(f)];
            expr.extend(owned(ct("mark")));
            expr.push(goto(&restore_name(f)));
            output.rule(expr);
        }
        preserve_unmanaged_sessions(&mut output);
        for n in &plan.local_networks {
            output.rule(vec![destination(n), ret()]);
        }
        // Selective mode ends here: unmatched new traffic keeps the system's
        // own routing (the base chain's accept policy); no mark, no NAT.
        if !selective {
            for f in [IpFamily::V4, IpFamily::V6] {
                output.rule(vec![
                    family(f),
                    json!({"counter":null}),
                    match primary_mark(plan, f) {
                        Some(mark) => goto(&selection_name(f, mark)),
                        None => reject(Some(f)),
                    },
                ]);
            }
        }
        chains.push(output);

        let mut reply = Chain::base("prerouting", "filter", "prerouting", -150);
        let mut egress = Chain::base("egress_guard", "filter", "postrouting", 99);
        if !plan.stopped.is_empty() {
            chains.push(quota_stop(plan));
            // Before the exemption of forwarded traffic below.
            egress.rule(vec![json!({"jump":{"target":QUOTA_STOP}})]);
        }
        egress.rule(vec![matches(meta("iif"), "!=", json!(0)), ret()]);
        controls(&mut egress, &plan.local_networks);
        let mut nat = Chain::base("source_nat", "nat", "postrouting", 100);
        for f in [IpFamily::V4, IpFamily::V6] {
            let Some(source) = source_proof(plan, f) else {
                continue;
            };
            for lane in plan.lanes.iter().filter(|l| ready(l, f)) {
                // Use the observed index itself; reloading an older guarded
                // plan must never resolve a reused name to a new device.
                let index = lane.identity.as_ref().expect("ready lane identity").ifindex;
                // `source` loads a family-specific conntrack key, so no nfproto
                // dependency: nft 1.1.6 dumps that dependency inconsistently.
                reply.rule(vec![
                    equal(meta("iif"), index),
                    equal(meta("iifname"), lane.interface.clone()),
                    equal(ct("direction"), "reply"),
                    source.clone(),
                    equal(ct("mark"), lane.mark),
                    mangle(meta("mark"), ct("mark")),
                    ret(),
                ]);
                let scope = vec![
                    equal(meta("iif"), 0),
                    equal(meta("oif"), index),
                    equal(meta("oifname"), lane.interface.clone()),
                    equal(ct("direction"), "original"),
                    source.clone(),
                    equal(ct("mark"), lane.mark),
                    equal(meta("mark"), lane.mark),
                ];
                let mut guard_expr = scope.clone();
                guard_expr.push(ret());
                egress.rule(guard_expr);
                let mut nat_expr = scope;
                nat_expr.push(json!({"counter":null}));
                nat_expr.push(json!({"masquerade":null}));
                nat.rule(nat_expr);
            }
        }
        // A deleted policy route must not send an already marked local flow
        // through the main default in the event-loop refresh interval.
        let mut invalid = owned(meta("mark"));
        invalid.push(json!({"drop":null}));
        egress.rule(invalid);
        chains.extend([reply, egress, nat]);
    }
    if let Some(scope) = guard {
        let mut chain = Chain::base("guard", "route", "output", -149);
        let mut networks = scope
            .iter()
            .flat_map(|p| p.local_networks.iter().copied())
            .collect::<Vec<_>>();
        networks.sort();
        networks.dedup();
        controls(&mut chain, &networks);
        for n in networks {
            chain.rule(vec![destination(&n), ret()]);
        }
        let plans = || scope.iter().copied();
        if plans().any(|p| p.unmatched_traffic == UnmatchedTraffic::UsePrimary) {
            // UsePrimary owns all new internet traffic: hold all of it back.
            chain.rule(vec![reject(None)]);
        } else {
            // Selective: hold back only what either side manages, i.e.
            // RouteLane-owned flows and the union of explicit rule scopes
            // (the same predicates as the verdicts). Everything else flows.
            for key in [meta("mark"), ct("mark")] {
                let mut expr = owned(key);
                expr.push(reject(None));
                chain.rule(expr);
            }
            let mut seen = Vec::new();
            for rule in plans().flat_map(|p| p.rules.iter()) {
                let mut expr = rule_predicates(rule);
                expr.push(reject(Some(rule.family)));
                if !seen.contains(&expr) {
                    seen.push(expr.clone());
                    chain.rule(expr);
                }
            }
        }
        chains.push(chain);
    }
    // nft list emits all chain definitions before all rules. Keep that exact
    // shape both for add batches (forward targets exist) and ownership proof.
    let mut objects = vec![
        json!({}),
        json!({"table":{"family":"inet","name":"routelane"}}),
    ];
    objects.extend(chains.iter().map(|c| c.object.clone()));
    objects.extend(chains.into_iter().flat_map(|c| c.rules));
    let seal = format!(
        "{POLICY_SEAL_PREFIX}{}",
        content_seal(&json!({"nftables":objects}))
    );
    objects.insert(2, Chain::regular(&seal).object);
    json!({"nftables":objects})
}
