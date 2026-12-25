# RouteLane

RouteLane is a Linux desktop application for policy-based multi-lane routing.
It can route selected domains, IP addresses, CIDR ranges, or applications
through different network interfaces. By default, traffic that matches no
enabled rule keeps the operating system's route. Routing that traffic through
the primary connection is an explicit choice (see
[Unmatched traffic](#unmatched-traffic-selective-routing)).

Current capabilities:

- GTK4/Libadwaita multi-lane profile management
- `Route`, `Direct`, and independently enabled/disabled `Block` rules
- IPv4 and IPv6 policy routing with nftables marking
- per-application lane selection with cgroup v2 process affinity
- a primary connection with approved backups and automatic, consent-bounded
  failover that keeps working while the GUI is closed
- a per-user daemon and versioned Unix-socket IPC
- a small system D-Bus helper authorized by Polkit
- kernel-derived Connection Health reports
- per-connection data usage, an optional monthly quota with notifications
  and an optional stop before it is full, and a 30-day local event history
- transactional apply, rollback, ownership checks, and conflict diagnostics
- development `.deb` and `.rpm` packages

## Architecture and security boundary

The GUI and `routelanectl` are unprivileged clients. They talk only to the
per-user daemon. The daemon compiles and validates profiles, then asks the
system helper to inspect or mutate the reserved RouteLane kernel resources.

```text
GTK UI / routelanectl
        |
        | versioned user Unix socket (0600)
        v
routelane-daemon
        |
        | system D-Bus + Polkit action io.github.routelane.apply
        v
routelane-helper (root, D-Bus activated)
        |
        +-- nftables table inet routelane
        +-- routing tables 20000..20099
        +-- rule priorities 10000..10099
        +-- marks 0x524c0001..0x524c0064
        +-- cgroups /sys/fs/cgroup/routelane.apps/*
```

The helper accepts typed plans rather than arbitrary commands. Before every
mutation it validates limits, exact resource ownership, generation, plan hash,
and live kernel state. A failed replacement is rolled back to the previous
generation. State journals are private root-owned files under `/run/routelane`.
The helper is activated through system D-Bus; it has no enable/install target
and is not intended to be started directly.

Any local user may ask the helper whether routing is active. The rules (sites,
addresses, applications) are shown only to the user who enabled routing and to
root, and the change signal on the system bus carries no policy details. The
helper moves only processes that run entirely as the requesting user. The
permanent security rules are in `AGENTS.md`.

Inspection never replays a journal or changes kernel resources, even after an
interrupted transaction. Recovery is deferred to an authorized mutating call.
The runtime journal survives a helper service restart, but not a reboot.
Application cgroup writes are confined to `/sys/fs/cgroup/routelane.apps`;
the rest of the cgroup filesystem remains protected in the helper service.

RouteLane does not use an external “what is my IP” service for health checks.
Connection Health compares the desired plan with lossless local interface,
route, rule, nftables, ownership, and conflict evidence.

## Guided desktop journey

1. Open RouteLane; if it is already running, its existing window is focused.
2. In Connections, add a named network interface and choose what happens if it
   becomes unavailable. Blocking assigned traffic is the protective default.
3. Add an installed program in Applications, or a domain/IP/CIDR in Rules.
   Editors save only when you select Save; Cancel and Escape discard the draft.
   Direct and Block rules do not require a connection definition.
4. Select Enable routing in the persistent status area. Complete the desktop
   Polkit prompt if requested. Saved settings and verified applied settings are
   shown separately; a disconnected daemon is not presented as inactive.
5. Start an application after its saved profile is verified. Applying to running
   processes requires a scope confirmation; other windows and browser tabs may
   be affected, and existing connections are not guaranteed to move.

Overview highlights what needs attention and the verified applied scope and
IPv4/IPv6 exits, and names the enabled applications and rules saved for each
connection. Saved preferences and local health evidence remain available
under Routing details. Connection lists and shortcuts stay in their own tabs;
usage charts and quota details are in the selected connection's detail window.
The system-tray menu shows verified status and offers the same guarded routing
actions as the window. "Quit interface" leaves routing running; turning routing
off is a separate action. See [Overview and tray behavior](docs/overview-and-tray.md).

Connections also provides an explicit **Make system primary (IPv4)** operation.
It compares the selected primary with the actual OS default and, after a separate
confirmation and NetworkManager authorization, saves only that profile's IPv4
route metric. The setting survives closing RouteLane. **Restore previous priority**
uses a private recovery record and refuses changed identities or unrelated settings.
This is not part of routing activation or automatic failover; it preserves
`PreserveSystem`. Safe updates require NetworkManager 1.44+; older or unsupported
managers remain usable for routing, but this action is unavailable. See
[System primary connection](docs/system-primary.md) for boundaries and recovery.
Rules and Applications keep Search and Add above their lists. Selecting a row
opens its editor; contextual menus provide editing, deletion and ordering.
Ctrl+F focuses search, Ctrl+N opens the current section's editor, F5 refreshes
the status, Alt+1 to Alt+5 switch sections, and Escape cancels dialogs. Preferences contains language settings, with confirmation before
saving a language change and exiting for restart.

Application routing applies to every new connection from the selected process
tree, including CDN, authentication, and browser verification endpoints. For a
browser this also means other tabs in the same browser process use that lane.
RouteLane does not decrypt HTTPS or infer third-party domains.
An application rule takes precedence over destination steering. Effective
explicit destination blocks still apply. If an earlier route only partially
covers a later block, an application rule for that address family may make
the ordering ambiguous. The preview and activation refuse this combination,
whichever connections are up at that moment, instead of silently changing the
outcome for other applications. Split the overlapping networks or move the
intended block before the route.

### CIDR input and duplicate rules

The rule target accepts networks such as `10.65.201.0/24` without quotes.
Host bits are normalized: `10.65.201.25/24` becomes `10.65.201.0/24`.
Within a profile, an equivalent source, target and action/connection cannot
be saved twice, even with a different ID, priority or enabled state. Domain
case and a trailing dot are ignored; an IP and its `/32` or `/128` equivalent
also count as duplicates. Overlapping but distinct networks and different
actions remain valid. Editing a rule does not conflict with itself.

The editor shows an actionable warning; configuration loading/saving and CLI
input enforce the same rule. Older configuration files containing duplicates
are rejected, not silently rewritten: remove or adjust the reported duplicate
before importing them. Existing journaled kernel state remains eligible for
exact ownership-verified cleanup.

Distinct domains can legitimately resolve to the same IP. The planner emits
one identical family/target/verdict while retaining first-match order and the
saved domain rules. New helper ApplyPlan requests with duplicate compiled
verdicts are rejected before kernel mutation. RouteLane uses nftables, not an
additional iptables backend, and does not remove other programs' rules.

Domain rules use the system resolver's IP snapshot from the approved preview.
While armed, the user daemon rechecks enabled domains 60 seconds after each
check completes. The system resolver supplies no TTL. An address that the
active rules do not cover triggers an Overview warning naming the domain:
**Reapply** to authorize a new snapshot. Answers that only lose addresses are
ignored, and the warning does not change Connection Health. A failed lookup
keeps the existing rules and is retried. Checks change kernel policy only when
the applied profile allows automatic addresses.
The preview for a reapply also adds the public addresses the daemon has seen for
the same domains since the last apply (up to 32 per domain, kept in memory), so
a domain whose DNS servers disagree does not warn again after every reapply.

**Automatic addresses** (the switch at the end of the Rules page, or
`routing.automatic_addresses`) is off by default. When a profile with it is
applied, new addresses of its enabled Route and Direct domain rules join the
same rule without another approval. The helper accepts public host addresses
only, at most 64 per rule and 512 in total until the next apply, at least 30
seconds apart, and only from the user who applied the profile. It adds no rule
and no connection, never extends a Block rule, and skips an address that
belongs to a connected network or that another rule treats differently; those
are still reported. The helper cannot check that an address really belongs to
the site: it trusts the DNS answers of the user's own daemon. Added addresses
are listed in Events and do not survive a deactivation or reboot.

**Site names on the rule's connection** (the second switch there, or
`routing.rule_dns`) is off by default. Normally every connection's DNS server
is asked for a site's address, so the other network can see which sites you
visit. When a profile with this setting is applied, the helper adds the names
of its enabled Route and Direct domain rules to the connection of the rule in
systemd-resolved, which then asks only that connection. The daemon looks the
names up there too. RouteLane never changes a DNS server, `/etc/resolv.conf` or
a saved connection; it removes exactly the names it added when routing is
turned off, and they do not survive a reboot. A connection that served other
names by default keeps doing so.

It has limits. Overview and `routelanectl status` name each site that is not
covered:

- A name also covers its subdomains, although their traffic needs its own rule.
- While the rule's connection is absent, its names are asked on the other one.
- A network manager may drop the names. They are checked after every network
  change and every 60 seconds; until then they can be asked elsewhere.
- Names inside a domain that another connection declares, for example a company
  network, stay there. So do single-word and `.local` names.
- A browser with its own secure DNS, and any program that contacts a DNS server
  itself, is not covered. The rule's own connection still sees the names.
- It needs systemd-resolved as the system's resolver, and a connection that
  systemd-networkd does not manage.

A browser using a different resolver may still miss the applied addresses.
Application affinity avoids depending on
domain IP snapshots for new connections from supported host processes.
Connection Health verifies local routing resources, not successful loading of
an arbitrary website.

A domain rule matches only that exact name. Subdomains, HTTP redirects to
another host, and CDN or download hosts need their own rules: for example,
`https://chatgpt.com/codex/install.sh` redirects to `releases.openai.com`,
which a `chatgpt.com` rule does not cover. `curl -sIL <url>` shows a redirect
chain. Wildcard domains (`*.example.com`) and service packs exist in the
profile format but are rejected when a profile is applied; they are not yet
supported. CDN addresses are often shared, so a domain rule can also steer
other sites that use the same IP. For work that reaches many hosts, such as an
installer, an application rule for a dedicated terminal is more reliable.

Host `.desktop` applications with a resolvable executable are supported.
Flatpak and Snap applications are detected as sandboxed integration cases and
are not part of the first application-routing release; they require separate
host/sandbox mediation rather than silently bypassing the selected lane.

RouteLane never asks for or stores a sudo password. Polkit controls the
authorization lifetime, and a missing desktop Polkit agent yields
`NeedsAuthorization` rather than silent escalation.

### Primary connection and automatic failover

In Connections, choose the primary connection for managed traffic, or follow
the system default, and order the approved backups. In `PreserveSystem`, only
rule-matched traffic uses RouteLane lanes; `Direct` uses the primary connection.
`UsePrimary` also manages unmatched internet traffic.
Changing the primary asks for confirmation; Cancel and Escape change nothing.
Enabling the profile requests one Polkit authorization that covers exactly
that policy, those connections and that user for the current boot. If the
primary loses carrier, its address or its default route, the helper sends new
managed connections through the first available backup without another prompt,
and returns to the primary once it has been stable for five seconds. Any change
to the policy, the connections or the user needs a fresh authorization. If an
address family has no available approved connection, its managed traffic is
blocked instead of leaving through another interface. Existing connections
are not moved. Overview shows the saved preference separately from the verified
effective connection.

Failover reacts to local link evidence (carrier, address and default-route
loss), not to internet reachability: a link that stays up while the upstream
network fails does not trigger it. If a transition cannot be committed and
verified, the helper keeps the previous plan in force, reports `Degraded`, and
retries the same transition after an increasing wait (2 s up to 60 s); new
link evidence is acted on at once.

### Unmatched traffic (selective routing)

Every schema-version-4 profile records what happens to traffic that matches no
enabled rule in `routing.unmatched_traffic`:

| Value | Behavior |
| --- | --- |
| `PreserveSystem` | Unmatched traffic keeps the operating system's own routing; RouteLane does not mark, NAT or reroute it. Default for new and migrated profiles. |
| `UsePrimary` | Unmatched internet traffic is also sent through the primary connection and its approved backups. Requires the user's explicit choice. |

The kernel plan uses this setting. `UsePrimary` retains the previous behavior;
it is never selected automatically for new or migrated profiles. Subnets of the
host's own interface addresses, including bridges that are not RouteLane
connections, stay on the system route unless a rule matches them. The GUI labels
`Direct` as “Use the primary connection” / “Ana bağlantıyı kullan”; it does not
bypass RouteLane through the operating system.

In `PreserveSystem`, unmatched traffic carrying another tool's packet or
connection mark, such as a VPN mark, is left untouched. An explicit `Route`
or `Direct` match on that traffic is rejected as an unsupported conflict,
never re-marked. `Block` rules still apply. During a transition, the temporary
guard holds back only the managed scope: the union of active and pending
explicit rules and RouteLane-owned flows. Unmatched traffic keeps flowing.
Entering or leaving `UsePrimary` keeps a broad guard.
During one armed runtime, a surviving connection ID and interface keep their
mark, table and priority. Removed slots are not reassigned, including after
helper restart or rollback. Exhausting the 100 slots refuses activation.
Cleanup ends this history; old connections are not migrated.

Connections offers a “Routing scope” (“Yönlendirme kapsamı”) selector with
choices “Route only matching rules” (“Yalnız kuralları yönlendir”) and “Route
all traffic” (“Tüm trafiği yönlendir”).
A change asks for confirmation; Cancel, Escape or closing the dialog changes
nothing. Every GUI activation first requests a read-only preview. The migration
notice, `UsePrimary` and any preview warnings require confirmation before
anything is saved or applied. If the preview is unavailable, nothing is saved
or applied. Overview shows saved scope separately from helper-verified applied
scope, including “Other traffic: managed by the operating system”.

The daemon IPC request `PreviewProfile` returns
`RoutingPreview { policy_hash, warnings }` for the exact profile and resolution
snapshot. `LocalNetworkRule { rule_id, network }` warns when an enabled
source-`Any` `Route`, `Direct` or `Block` rule overlaps a network the helper
observes as directly connected, such as a lab or VM bridge.
`AllTrafficRule { rule_id }` warns for an enabled source-`Any`, target-`Any`
rule. Local or lab access covered by an explicit rule follows that rule even
in `PreserveSystem`; edit or disable the rule if that is unintended. The
preview describes local policy only; it does not prove a site or lab is
reachable.

**Check a site** (Rules page, main menu, Ctrl+K, or `routelanectl explain`)
answers which connection new traffic to a site name, address or pasted URL
uses, which rule decides it, and whether the connections' DNS servers give
different answers. The read-only `ExplainDestination` request evaluates the
applied plan in kernel rule order; it sends no traffic to the site, only DNS
lookups. Per-connection answers need systemd-resolved. Application rules
depend on the program and are not part of the answer, and the result does not
show that the site loads.

`ApplyPreviewed` consumes a matching snapshot (up to eight recent previews,
120 seconds each). Changing a live rule, including disabling it, uses the
same flow. The daemon checks the profile and local impact before activation;
the helper checks the impact again after authorization. On
`DAEMON_PREVIEW_STALE`, review and apply again. An already saved draft
is not proof that activation succeeded.

[Selective routing verification](docs/selective-routing-verification.md)
records PASS evidence only in an Ubuntu 24.04 x86_64 disposable VM, including
lab/unmatched traffic, explicit lanes, guarded rollback, foreign marks,
schema-2 journal cleanup and the installed package's system-bus/Polkit
acceptance with a test Polkit rule. The interactive Polkit agent, Debian,
Fedora and aarch64 are **NOT VERIFIED**; the record lists the remaining gaps. The [design](docs/superpowers/specs/2026-10-22-selective-routing-design.md)
and [plan](docs/superpowers/plans/2026-10-22-selective-routing.md) describe the
feature decisions.

### Data usage, quota and event history

Connections shows each connection's download and upload: today for a
connection without a quota, the current period for one with a quota. Opening a
connection shows its quota, period totals and a daily chart ("Bu dönem",
"Son 7 gün", "Canlı hız"). The numbers are the network interface's own
counters (`/sys/class/net/<interface>/statistics`), sampled by the user
daemon every 30 seconds and every second while a connection's detail is
open; they are counted per connection ID and labelled approximate. Time the
daemon was not running is not counted, and an interface replaced or reset
starts from zero. GB means 10⁹ bytes.

A quota is optional and set per connection with "Kota ayarla": a monthly
limit, a reset day (1–31; a missing day uses the month's last day, at local
midnight), a warning threshold (default 80%) and a manual "used this period"
value to match the operator's counter. The quota counts the interface's total
traffic. At the warning threshold and when the quota is full RouteLane shows a
desktop notification (or a toast while the window is open), once per period.
Unless you turn on the stop below, that is all it does. A quota belongs to the network
interface, so a phone's Wi-Fi hotspot on the same Wi-Fi adapter as other
networks counts them too; the quota window says so for wireless adapters.
Quotas by Wi-Fi network (SSID) are a later item.

**Stop before the quota is full** ("Kota dolmadan bağlantıyı durdur" in the
quota window, or the connection's ID in `routing.quota_stop`) is off by default
and is disclosed and authorized once, when the profile is applied. At the stop
point (default 95% of the quota, 50–100) the helper drops everything that leaves
through that connection: ruled and unruled traffic, applications, virtual
machines and open downloads. Nothing moves to another connection, whatever
its "if the connection goes down" setting says. Its own local network, for
example the modem's page, stays reachable. The connection opens by itself when a new period starts,
when you raise the quota or correct the used amount, or with "Bu dönem yine de
kullan" on Overview, which lasts until the quota renews. Each stop and reopening
is notified and listed in Events; Overview, the tray menu, site checks and
`routelanectl status` show it.

Its limits:

- It works only while routing is on and the user daemon runs. Usage while
  neither runs is not counted either.
- It can overshoot. Usage is read every 2 seconds within 4 GB of the stop point,
  and packets already on their way still arrive. Keep a margin, because the
  operator's counter can differ.
- While a password question for another change is open, a stop waits for it.

Each row on Connections shows that connection's own usage: today's totals,
the last seven days, or the quota bar for this period. Full charts are available
only in connection details; Overview lists quota warnings in "needs attention"
once they reach the warning threshold. The
Events tab holds the event history: profile applied or turned off, failed
applies and their rollback, rules applied, failover and failback, attention
states and quota thresholds, with filters. Events are kept for 30 days (at most 5,000)
and can be cleared; they never contain connection addresses.

Files, all mode 0600 and never sent anywhere:
`~/.config/routelane/usage-settings.json` (quotas),
`~/.local/state/routelane/usage-v1.json` (daily totals) and
`~/.local/state/routelane/events-v1.jsonl` (events); `XDG_CONFIG_HOME` and
`XDG_STATE_HOME` are honoured. A corrupt file is set aside as
`*.corrupt-<time>` and started fresh.

Not yet included: how much of the traffic RouteLane itself routed, and the
live connection list with server names. They need helper changes and follow
in separate plans.

### Protocol versions and upgrades

Configuration and desired-profile documents use schema version 4. Clients
and the daemon use IPC protocol 5; runtime activation uses runtime protocol 3,
with helper journal version 3. Older GUI and CLI requests are rejected with
`IPC_UNSUPPORTED_PROTOCOL_VERSION`. A helper that cannot answer
`GetRuntimeProtocol` with 3 causes `DAEMON_HELPER_PROTOCOL_MISMATCH` before any
configuration save or kernel change. Previewed activation also requires
`Helper2.ActivatePreviewed`; it cannot fall back to an older helper.
Upgrade the GUI, CLI, daemon and helper together.

A schema-2 helper journal from an older RouteLane installation is cleanup-only.
Read-only `Inspect` reports `DAEMON_LEGACY_CLEANUP_REQUIRED`, and modern
activation is refused. Authorized cleanup removes exactly the ownership-verified
RouteLane resources; then activate the profile again with fresh authorization.
Sessions RouteLane marked earlier are not migrated; open new connections.

## Build

From a source checkout, install RouteLane as your normal user:

```bash
./scripts/install-from-source.sh
```

The script detects Ubuntu/Debian or Fedora, lists missing build dependencies
and asks before installing them. It builds the native `.deb` or `.rpm` as your
user, asks before installing that package, then runs `routelanectl doctor`.
Only package manager commands use sudo. Other distributions should use the
manual build steps below and provide equivalent native packaging.
Ubuntu 22.04/24.04/26.04, Debian 12/13 and Fedora 43/44 are the validation
targets; other releases print a warning and continue. This does not replace
the release validation gate below.

Options can be combined:

| Option | Effect |
| --- | --- |
| `--yes` | Accept dependency and package installation prompts |
| `--dry-run` | Query the system and print planned commands without running builds, installs or doctor |
| `--skip-deps` | Skip build dependency detection and installation |
| `--build-only` | Build the native package without installing or running doctor |
| `--help` | Show usage |

Install Rust stable with rustup before running the script. The minimum
supported Rust version (MSRV) is **1.87**, declared in `Cargo.toml`.
The installer checks `cargo` and `rustc` on PATH and prints instructions if
Rust is missing or too old; it never downloads or runs rustup for you.

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# Open a new shell after installation so cargo and rustc are on PATH.
rustup update stable
```

For a manual build, install the build dependencies for your distribution:

```bash
# Ubuntu / Debian
sudo apt-get update && sudo apt-get install -y build-essential pkg-config libgtk-4-dev libadwaita-1-dev
# Fedora
sudo dnf install -y gcc pkgconf-pkg-config gtk4-devel libadwaita-devel rpm-build
```

Build all four binaries with the checked-in lockfile, then use the packaging
script for your distribution (it also performs the locked release build):

```bash
cargo build --release --bins --locked
./packaging/deb/build-deb.sh  # Ubuntu / Debian
# Or: ./packaging/rpm/build-rpm.sh  # Fedora
```

Each packaging script reports `Created <path>` for its artifact under `dist/`.
Install that exact path with `sudo apt install -y /absolute/path/to/package.deb`
or `sudo dnf install -y /absolute/path/to/package.rpm`. Runtime dependencies
are installed by the package manager. Then check the installation:

```bash
routelanectl doctor
routelanectl doctor --json
```

Doctor is read-only and needs no root access. It checks installed binaries,
integration files, Polkit, D-Bus activation registration, kernel tools, cgroup
v2, and the user daemon. Doctor itself sends only `GetStatus` to the daemon,
never calls a helper method, and changes nothing. The daemon answers through
its normal read-only helper `Inspect` path, the same as `routelanectl status`
and the GUI, which may D-Bus-activate the helper.
Text output includes fixes and a summary; JSON is an array of checks.
Exit 0 means no FAIL results (warnings may remain); exit 5 means at least one
installation check failed. The installer preserves doctor's exit code after
installation, so a failed check does not mean the package was not installed.

Remove the package with `sudo apt remove routelane` (Ubuntu/Debian) or
`sudo dnf remove routelane` (Fedora). Deactivate routing first; see the removal
notes below. Package managers own installation, upgrades and removal.

RouteLane itself is not supported as a Flatpak or Snap: its root helper,
system D-Bus/Polkit integration and host network access require native system
integration. `cargo install` only installs binaries and cannot supply that
integration. The helper must be installed at the fixed root-managed path
`/usr/lib/routelane/routelane-helper`, referenced by the D-Bus service,
systemd units, Polkit policy and tmpfiles integration; copying binaries alone
is insufficient.

The four binaries are:

| Binary | Purpose |
| --- | --- |
| `routelane` | GTK desktop application |
| `routelane-daemon` | per-user routing daemon |
| `routelanectl` | command-line client and installation checks |
| `routelane-helper` | privileged system D-Bus helper |

## Development `.deb`

```bash
./packaging/deb/build-deb.sh
```

The script builds in a private temporary root, creates a uniquely named
artifact under `dist/`, and verifies required paths, modes, and root ownership.
Its runtime dependencies include `nftables`, `iproute2`, `polkitd` (or
`policykit-1` on Ubuntu 22.04), `dbus`, and `systemd`, in addition to
GTK/Libadwaita.

This `.deb` is a Phase 1 development-verification artifact. Producing it does
not by itself establish official Ubuntu, Debian, or Fedora release support, and
it is not an RPM validation result.

Installed integration files:

| Path | Purpose |
| --- | --- |
| `/usr/bin/routelane` | GTK client |
| `/usr/bin/routelane-daemon` | user daemon |
| `/usr/bin/routelanectl` | CLI client |
| `/usr/lib/routelane/routelane-helper` | fixed, root-managed helper path |
| `/usr/lib/systemd/user/routelane-daemon.service` | user service |
| `/usr/lib/systemd/system/routelane-helper.service` | D-Bus-activated system service |
| `/usr/lib/tmpfiles.d/routelane.conf` | create the helper's isolated application cgroup subtree |
| `/usr/share/dbus-1/system-services/io.github.routelane.Helper.service` | D-Bus activation |
| `/usr/share/polkit-1/actions/io.github.routelane.policy` | Polkit policy |

## Development `.rpm`

```bash
./packaging/rpm/build-rpm.sh
```

Run it on Fedora with `rpm-build`, `cargo`, and the GTK4/Libadwaita
development packages. The rpm installs the same files, modes, and lifecycle
scripts as the `.deb`, with `polkit`, `nftables`, `iproute`, `dbus`, and
`systemd` as runtime dependencies, and is written under a unique name in
`dist/`. Building it is not a Fedora validation result; current evidence and
NOT VERIFIED rows are in `docs/primary-failover-verification.md`.

## Phase 1 usage

The GUI starts the user daemon through its normal desktop integration. For
manual testing:

```bash
systemctl --user start routelane-daemon.service
routelanectl status
routelanectl status --json
routelanectl doctor
routelanectl doctor --json
routelanectl apply-profile ./profile.json
routelanectl apply-profile ./config.json --profile Work
routelanectl apply-profile ./config.json --profile Work --acknowledge-routing-impact
routelanectl explain chatgpt.com
routelanectl explain https://chatgpt.com/ --json
routelanectl deactivate
```

`routelanectl` uses the same canonical daemon IPC client as the GUI for routing
commands; `doctor` runs local installation checks. Its Phase 1 surface is intentionally limited to the commands above. `status` also prints
the runtime phase and the preferred and effective exit for each address
family.

```text
routelanectl apply-profile <config.json> [--profile <id-or-name>] [--acknowledge-routing-impact]
```

`apply-profile` always requests a read-only preview before `ApplyPreviewed`.
A migrated document (`routing_notice_pending`), `UsePrimary`, or any preview
warning requires `--acknowledge-routing-impact`. Without the flag, it explains
the impact and returns exit code 6 before `ApplyPreviewed`, leaving the input file
unchanged. An unavailable preview (`DAEMON_PREVIEW_UNAVAILABLE`) always refuses
with exit code 4, even with the flag. Apply is sent once; a timeout is reported
and never replayed. The CLI never rewrites its input file, so a
migrated document asks for the flag on every run until it is saved as schema version 4
(for example by opening and saving it in the desktop application).

CLI exit codes:

| Code | Meaning |
| --- | --- |
| 0 | Success (doctor may still report warnings) |
| 2 | Invalid command or arguments |
| 3 | Invalid configuration or profile selection |
| 4 | Daemon/IPC failure, including unavailable preview or timeout |
| 5 | At least one doctor installation check failed |
| 6 | Routing-impact acknowledgement required; nothing applied |

`apply-profile` reads the same schema-version-4 configuration document as the
desktop application. Schema-version-3, version-2 and legacy documents are
migrated to version 4 on load without being rewritten; rules, IDs, lanes and
the primary selection are kept, `unmatched_traffic` is proposed as
`PreserveSystem`, and every migrated profile is inactive. When the document has one profile, no selector is needed.
For multiple profiles, `--profile <id-or-name>` is required; missing, duplicate,
ambiguous, or unknown selectors fail locally before daemon contact. Bare
profile JSON is not accepted. Input must be a current-user-owned regular file
without group/other write permission and is capped at 1 MiB; symlinks, FIFOs,
devices, and oversized files are rejected.

```json
{
  "schema_version": 4,
  "language": "en",
  "profiles": [
    {
      "id": "work",
      "name": "Work",
      "enabled": false,
      "lanes": [
        {
          "id": "vpn",
          "name": "VPN",
          "interface": "wg0",
          "fallback_lane": null,
          "failure_policy": "Inactive"
        }
      ],
      "rules": [],
      "routing": {
        "unmatched_traffic": "PreserveSystem",
        "primary": "FollowSystemDefault",
        "backups": [],
        "automatic_failover": true
      }
    }
  ]
}
```

Every version-4 profile requires a `routing` object with these four fields;
unknown fields are rejected. The optional `automatic_addresses` and `rule_dns` are
`false` when omitted; the optional `quota_stop` lists the lane IDs that may be
stopped before their quota is full. `unmatched_traffic` is `"PreserveSystem"` or
`"UsePrimary"`, `primary` is either `"FollowSystemDefault"` or
`{"Lane": "<lane-id>"}`, and `backups` lists the lane IDs the user approved
for failover.

The desktop configuration is schema version 4 and is stored at
`~/.config/routelane/config.json`. Stored profiles are inactive on load; a user
must explicitly apply one.

## Uninstalling

```bash
sudo apt remove routelane    # Debian/Ubuntu
sudo dnf remove routelane    # Fedora
```

Removing the package deletes every file it owns (there are no conffiles), stops
and disables `routelane-helper.service`, and best-effort stops
`routelane-daemon.service` for any active user session. `~/.config/routelane/config.json`
is not owned by the package and is left in place for each user.

Disable routing (GUI toggle or `routelanectl deactivate`) **before** removing the
package if routing is currently active. Tearing down the live kernel routing
state (the `inet routelane` nftables table, rule priorities 10000-10099, and
routing tables 20000-20099) requires RouteLane's privileged Polkit action,
which needs an interactive prompt — a package removal script cannot satisfy
that non-interactively, so it cannot be done automatically during removal.
If you remove the package while routing was still active, the removal script
detects and warns about any leftover kernel state and prints the exact
commands to clear it manually. Upgrades only try-restart running services; the
ownership journal under `/run/routelane` and each user's configuration are
kept.

## Troubleshooting a GUI crash

The desktop launcher runs `RUST_BACKTRACE=1 routelane`, and its stderr,
including any panic message and backtrace, is captured by the user journal
under the app-launch scope. If the window closes unexpectedly right after
opening, check:

```bash
journalctl --user -g routelane --since "-10 min"
```

`cargo fmt`/`cargo test`/`cargo clippy` cannot catch a crash that only
happens once the compiled binary actually runs (for example, a `RefCell`
double-borrow reachable only from a live GTK callback) — a GUI crash always
needs an actual launch to reproduce and the journal to diagnose.

## Official first-release support gate

The first official RouteLane release will not be published until every cell in
this matrix is green in CI and release validation:

| Distribution | Versions | Architectures |
| --- | --- | --- |
| Ubuntu | 22.04, 24.04, 26.04 | x86_64, aarch64 |
| Debian | 12, 13 | x86_64, aarch64 |
| Fedora | 43, 44 | x86_64, aarch64 |

All three distribution families are in official support scope from the first
release. A package-format check on only one family is not enough to open the
release gate. Kernel namespace integration, package installation, systemd user
activation, system D-Bus activation, Polkit authorization, GTK launch, and
rollback/health scenarios must pass for every listed distribution and
architecture.

**Gate status: open.** Ubuntu 22.04, 24.04 and 26.04 on x86_64 have recorded
kernel, system-bus/Polkit, upgrade, reboot and removal runs for the primary
failover work (26.04 with intermittent failures in two counter- and
threshold-based root tests). Debian, Fedora (the rpm was only built in a
container), aarch64, the interactive Polkit agent, GTK launch per distribution
and CI are **NOT VERIFIED**. These are primary-failover results, not selective
routing release validation. Selective routing has Ubuntu 24.04 x86_64 VM kernel
and system-bus evidence only; its interactive Polkit agent, Debian, Fedora and
aarch64 gates remain **NOT VERIFIED**. Details:
[primary failover verification](docs/primary-failover-verification.md) and
[selective routing verification](docs/selective-routing-verification.md).

## Testing

See [the reliability audit](docs/reliability-audit.md) for earlier fixes and
[the failover verification record](docs/primary-failover-verification.md) and
[selective routing verification](docs/selective-routing-verification.md) for
kernel, package and distribution evidence. Historical results are
not current evidence; rerun the commands below.

Rootless checks:

```bash
cargo fmt --check
cargo test --all-targets
cargo clippy --all-targets --all-features -- -D warnings
cargo build --release --bins
./packaging/deb/build-deb.sh
```

`tests/primary_packaging_contract.rs` checks that the deb and rpm ship the
same files and lifecycle and that the helper keeps its hardening.

The real GTK window and add dialogs can also be tested without the user's
desktop session or configuration. This needs `dbus-run-session` and
`gtk4-broadwayd`, but no root access or new Rust dependencies:

```bash
bash scripts/run-gtk-smoke.sh
```

The script uses a private session bus and temporary configuration/runtime
directory. It opens the actual window, exercises both add dialogs, and checks
that refresh preserves search, row identity and focus. It also covers safe
dialog cancellation, validation, language confirmation and once-only application
launch submission. It is a smoke test, not end-to-end network verification.

Root namespace integration is separate:

```bash
./scripts/run-root-integration.sh
```

Exit 77 means the environment cannot run the root namespace suite. It is a
skip, not a pass, and must be reported as **NOT VERIFIED**. Run it only in an
authorized disposable VM, never on a workstation. The real system-bus/Polkit
acceptance (`tests/root/system_bus_acceptance.sh`) installs the package and
refuses to run unless `ROUTELANE_DISPOSABLE_VM` equals the VM's hostname.

## License

RouteLane is licensed under the GNU General Public License version 3 only
(`GPL-3.0-only`). See `LICENSE`.
