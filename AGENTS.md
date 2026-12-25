# Repository Guidelines

## Project Structure & Module Organization

RouteLane is a Rust 2021 Linux desktop application using GTK4/Libadwaita. `src/ui/` contains the desktop interface; `src/domain/` and `src/config/` define profiles and persistence. `src/backend/` implements planning, topology, nftables, and privileged transactions. `src/daemon/` serves user IPC; `src/application/` handles process affinity. `src/bin/` contains the daemon, helper, and CLI entry points.

Integration contracts live in `tests/*_contract.rs`, reusable evidence in `tests/fixtures/`, and opt-in kernel tests in `tests/root/`. Desktop/service assets are in `data/`; Debian packaging is in `packaging/deb/`. Read `docs/superpowers/specs/` and `docs/superpowers/plans/` for feature decisions.

## Build, Test, and Development Commands

Install Rust stable and GTK4/Libadwaita development packages first. In this workspace, prefix shell commands with `rtk`; use `rtk proxy` for unsupported commands.

- `rtk cargo build --release --bins`: build all four binaries.
- `rtk cargo run --bin routelane`: launch the desktop client; installed daemon/helper integration is separate.
- `rtk cargo test --all-targets`: run rootless unit and contract tests.
- `rtk proxy cargo fmt --all -- --check`: check formatting.
- `rtk cargo clippy --all-targets -- -D warnings`: reject lint warnings.
- `rtk proxy bash scripts/run-gtk-smoke.sh`: exercise GTK in an isolated session.
- `rtk proxy bash packaging/deb/build-deb.sh`: produce a development `.deb`, not install it.

## Coding Style & Naming Conventions

Use rustfmt defaults, four-space indentation, `snake_case` functions/modules, and `PascalCase` types. Keep privileged interfaces typed and narrowly scoped. Preserve compatible GTK/Libadwaita versions; justify new dependencies. Keep UI text consistent with `src/ui/i18n.rs`.

## Testing Guidelines

Use Rust `#[test]`/async tests and descriptive behavior names. Add regression coverage before changing routing, ownership, or rollback behavior. Run focused contracts, then the rootless suite. Compile kernel tests with `rtk cargo test --test root --features root-integration --no-run`; execute only in an authorized disposable VM. Exit 77 is **not verified**, never a pass. Compilation does not prove traffic or Polkit behavior.

## Commit & Pull Request Guidelines

Follow existing scoped messages: `feat(routing): ...`, `fix(nftables): ...`, `docs: ...`. Preserve unrelated dirty changes; stage only intended hunks. Describe scope, linked issues, verification, compatibility changes, and remaining risks. Include screenshots for UI changes.

## Security & Configuration

Never flush global firewall/conntrack state or rewrite foreign routes, DNS, or global tunables. One approved exception for DNS: with `routing.rule_dns` on, the helper adds the names of the authorized profile's site rules to a connection in systemd-resolved's runtime state and removes exactly those; it never writes a DNS server, `/etc/resolv.conf` or a saved connection. Mutate only validated RouteLane-owned resources. User approval does not replace ownership proof. Never store sudo passwords or secrets. Ubuntu, Debian, and Fedora require separate release validation.

## Permanent Security Rules

These rules apply to every change and to every security review.

1. **Every way into the root helper is authorized or reviewed.** A helper D-Bus method asks Polkit before it parses input, observes the kernel or changes anything. A method without that question needs a stated reason, its own caller check, and an entry in `tests/security_contract.rs`.
2. **Act only for the caller.** Resolve the caller's UID from the bus, never from the request. Do not move, change or reveal what belongs to another user; broadcasts carry no policy details. Calls without a Polkit question take a `caller_turn`, so one user cannot block others.
3. **Treat outside text as data.** Bound the size before parsing. Escape connection, site and file names for the place they are shown: GTK markup, notifications, terminal output. Never build a shell command or an nftables rule from unvalidated text.
4. **No known vulnerable dependency.** `cargo audit` must pass; CI runs it on every change and weekly. Fix a finding by updating; do not add an ignore entry without the user's approval and a written reason.
5. **A fix needs a regression test that failed first**, for the right reason. Never weaken or delete a security test to make a change pass.
6. **Before calling security work finished**, check every item: helper methods and callers, files and permissions, process handling, outside text, dependencies, service and package files, and the open risks in `docs/handoff.md` section 8. Run the full suite, both Clippy feature sets and `cargo audit`, and run the kernel and system-bus tests in an approved disposable VM.
7. **Report honestly.** Never report that all vulnerabilities are closed: a review can only say what was checked, what was fixed, what stays open and what is NOT VERIFIED. Record that in `docs/handoff.md`.
