# Quota Stop Implementation Plan

> **For agentic workers:** use superpowers:executing-plans, task by task. The user chose inline work on `main` (no worktree, no subagents).

**Goal:** stop everything that leaves by a metered connection before its quota is exceeded.

**Architecture:** the authorized profile lists the connections that may be stopped (`routing.quota_stop`). The daemon compares measured use with the stop point and tells the helper which of them to stop. The helper keeps that set in its runtime record and compiles it into a `quota_stop` nftables chain.

**Tech Stack:** Rust 2021 (MSRV 1.87), nftables, zbus 5; no new dependency.

**Spec:** `docs/superpowers/specs/2026-12-25-quota-stop-design.md`

## Global Constraints

- Off by default; every new field is omitted while unused, so existing policies and journals keep their hashes. Config 4, IPC 5, runtime 3 and journal 3 stay.
- Without a Polkit question the helper may only stop, or stop no longer, connections that the authorized profile lists, for the grant's owner.
- A stop never moves traffic to another connection and never edits a route, NAT, conntrack or another table.
- No root test and no live change on this computer.

## Decisions the spec left open

- The match is the interface **name**, as in the quota's own counters: a modem that is plugged in again stays stopped although its grant ended.
- Exempt local networks come from the interface's own addresses, not from link routes: a VPN's `0.0.0.0/1` must not reopen the internet.
- `quota_stop` is a chain of its own, jumped to first in `egress_guard`; its exemptions return there, so the other guards still apply. Forwarded traffic is covered.
- The change is one atomic ruleset replacement, like an address extension.
- "Use anyway" is a date in the quota settings (the period's first day), so it ends by itself and needs no new request.
- A new activation by the same user keeps a stop that the new profile still allows; the daemon follows at once.
- Sampling every 2 s starts 4 GB before the stop point (1 Gbit/s for 30 s), not 1 GB.

## Review Focus

- A private site must not appear on the other connection while its own is stopped.
- A modem unplugged and plugged in again while stopped.
- The clock passes a renewal day while the computer sleeps.
- The switch is on but no quota is set, or the quota is turned off while stopped.
- Another local user calling the new method or reading Inspect.

### Task 1: policy, plan and ruleset
**Files:** `src/domain/routing.rs`, `src/backend/plan.rs`, `src/backend/nft_document.rs`, `tests/nftables_contract.rs`, `tests/support/nft_eval.rs`.
**Produces:** `RoutingPolicy.quota_stop: BTreeSet<LaneId>`; `KernelPlan.stopped: Vec<StoppedConnection { lane, interface, local_networks }>`.
- [x] Failing tests: omitted when empty; unknown lane refused; open, marked, unmarked and forwarded traffic dropped; own network, DHCP and ND kept; other connection untouched; sealed and rendered.
- [x] Implement; tests pass.

### Task 2: helper
**Files:** `src/backend/runtime.rs`, `src/backend/privileged.rs`, `src/bin/routelane_helper.rs`, `tests/security_contract.rs`.
**Produces:** `StopRequest { protocol_version, expected_generation, stopped }`; `PrivilegedBackend::set_stopped_connections`; D-Bus `SetStoppedConnections(s) -> s` (`RuntimeStatus`); `RuntimeStatus.stopped: BTreeSet<LaneId>`.
- [x] Failing tests: every refusal; one atomic change; survives failover, restart and re-activation; wait after a failure; frozen when the journal names an unlisted lane; hidden from other users.
- [x] Implement; tests pass.

### Task 3: measurement and daemon
**Files:** `src/usage/quota.rs`, `src/usage/service.rs`, `src/usage/events.rs`, `src/usage/notify.rs`, `src/daemon/service.rs`.
**Produces:** `LaneQuota.stop_percent: u8` (95), `LaneQuota.use_anyway: Option<LocalDate>`; `UsageService::exhausted(&[Lane]) -> BTreeSet<LaneId>`; events `QuotaStopped`, `QuotaReopened`.
- [x] Failing tests: stop point, renewal, correction, raised quota, override; quick sampling; stop and release calls; retry; nothing without the opt-in.
- [x] Implement; tests pass.

### Task 4: UI, CLI, documents
**Files:** `src/ui/*`, `src/bin/routelanectl.rs`, `README.md`, `AGENTS.md`, `CLAUDE.md`, `docs/handoff.md`, root scenario.
- [x] Failing tests: switch and percent in the quota window; disclosure in window and CLI; the stop and "Use anyway" on Overview, tray and `status`; events in both languages.
- [x] Implement; full check, security checklist, commit.
