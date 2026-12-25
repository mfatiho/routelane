# Architecture and security

What RouteLane consists of, what it may change on your system, and where its
limits are. For everyday use, see the [user guide](user-guide.md).

**On this page:** [Parts](#parts) · [What it may change](#what-it-may-change) ·
[Who may do what](#who-may-do-what) · [Traffic](#how-traffic-is-decided) ·
[Site names](#site-names-and-addresses) · [Failover](#failover) ·
[Usage and quota stop](#usage-and-quota-stop) ·
[Versions](#versions-and-upgrades) · [Known limits](#known-limits)

## Parts

```text
RouteLane window / routelanectl       no privileges
        |
        |  user socket, mode 0600
        v
routelane-daemon                      your user: rules, DNS lookups, usage
        |
        |  system D-Bus, Polkit action io.github.routelane.apply
        v
routelane-helper                      root: applies one checked plan
```

| Program | Role |
| --- | --- |
| `routelane` | Desktop application |
| `routelanectl` | Command line |
| `routelane-daemon` | User service; keeps working when the window is closed |
| `routelane-helper` | Small root service, started by D-Bus when needed |

The helper accepts typed plans, never commands. Before each change it checks
limits, ownership, the plan's hash and the live kernel state. If a change
fails, it returns to the previous plan.

## What it may change

RouteLane writes only to resources reserved for it:

| Resource | Range |
| --- | --- |
| nftables table | `inet routelane` |
| Routing tables | `20000..20099` |
| Rule priorities | `10000..10099` |
| Packet marks | `0x524c0001..0x524c0064` |
| Application groups | `/sys/fs/cgroup/routelane.apps/*` |
| State | `/run/routelane` (root only, cleared by a reboot) |

There are three narrow additions:

- **`src_valid_mark`** on a selected interface, when strict reverse-path
  filtering needs it. The old value is restored.
- **Site names in systemd-resolved**, only with `routing.rule_dns`. The helper
  removes exactly the names it added.
- **The IPv4 priority of one NetworkManager profile**, only when you select
  *Make system primary*. NetworkManager authorizes this itself.
  [Details (Turkish)](system-primary.md)

It never changes the main routing table, DNS servers, `/etc/resolv.conf`,
another program's firewall rules or global kernel settings. It never deletes a
resource it cannot prove is its own, even with your approval.

## Who may do what

- **Turning routing on or changing it needs authorization.** One approval covers
  exactly that policy, those connections and that user, until the next reboot.
- **No password is requested or stored by RouteLane.** Polkit asks for it.
  Without a Polkit agent the result is `NeedsAuthorization`.
- **Any local user can ask whether routing is on.** Only the user who turned it
  on, and root, can see the rules.
- **Three automatic changes need no new question**, because the first approval
  covers them: failover between approved connections, new site addresses, and
  the quota stop. The helper checks the user, the approved profile and its
  current state each time.
- **Reading never repairs.** After an interrupted change, recovery waits for an
  authorized request.

The permanent security rules are in [AGENTS.md](../AGENTS.md).

## How traffic is decided

1. An enabled rule matches: its action applies.
2. No rule matches: `routing.unmatched_traffic` decides.

| Value | Behavior |
| --- | --- |
| `PreserveSystem` (default) | RouteLane does not mark, translate or reroute this traffic |
| `UsePrimary` | It uses the primary connection and its approved backups |

Details that matter:

- **Local networks** of the computer, including virtual-machine bridges, stay
  on the system route unless a rule matches them. The preview warns when a rule
  covers one.
- **"Use the primary connection"** (`Direct` in the file) is not a bypass around
  RouteLane.
- **Traffic marked by another tool**, such as a VPN, is left alone unless an
  explicit rule matches it. Then it is rejected, never re-marked.
- **Application rules** come before site routes. Block rules still apply. If an
  earlier route only partly covers a later block, an application rule would make
  the order unclear, so activation is refused.
- **Application rules cover the program's whole process tree**, but only for
  processes that run entirely as you.
- **During a change**, managed traffic is held back for a moment. Unmatched
  traffic keeps flowing, except when entering or leaving `UsePrimary`.

### Preview before every change

The daemon returns a `RoutingPreview` for the exact profile and DNS answers.
Applying uses that same preview (kept for 120 seconds, at most eight). If
something changed meanwhile, the result is `DAEMON_PREVIEW_STALE` and nothing
is applied: review and apply again. The preview describes local policy. It
does not prove that a site is reachable.

## Site names and addresses

A site rule works with the addresses the system's DNS returns when you apply it.

- The daemon checks the names again every 60 seconds. A new address that the
  rules do not cover causes a warning. Lost addresses do not.
- Reapplying also adds public addresses seen since the last apply, at most 32
  per site, kept in memory.
- A browser with another resolver may get different addresses.

**Automatic addresses** (`routing.automatic_addresses`): public addresses only,
at most 64 per rule and 512 in total until the next apply, at least 30 seconds
apart. Block rules are never extended. An address that belongs to a connected
network, or that another rule treats differently, is skipped and reported. The
helper cannot verify that an address belongs to the site; it trusts the user's
DNS answers.

**Site names on the rule's connection** (`routing.rule_dns`): the names are
checked after each network change and every 60 seconds.

- A name covers its subdomains for DNS, but their traffic needs its own rule.
- While the connection is absent, names are asked on the other one.
- If a network manager drops the names, they may be asked elsewhere until the
  next check.
- Names inside another connection's own domain, single-word names and `.local`
  names stay where they are.
- Programs with their own DNS are not covered.
- It needs systemd-resolved, and a connection that systemd-networkd does not
  manage.

## Failover

- It reacts to the loss of the link, address or default route, not to internet
  reachability.
- IPv4 and IPv6 are decided separately. A family without an approved connection
  is blocked.
- It returns to the primary after 5 stable seconds. Open connections do not
  move.
- If a switch cannot be completed and verified, the previous plan stays, the
  state becomes `Degraded`, and it retries after 2 to 60 seconds or on the next
  network change.

## Usage and quota stop

Usage comes from the interface counters in `/sys/class/net`, read every 30
seconds, or every second while a connection's details are open. 1 GB is 10⁹
bytes. An interface that is replaced or reset starts from zero.

The quota belongs to the interface. Wi-Fi networks used with the same adapter
are counted together.

The quota stop (`routing.quota_stop`) drops everything that leaves through that
interface: ruled, unruled and forwarded traffic, and open connections. Its own
local network stays reachable.

- Within 4 GB of the stop point, usage is read every 2 seconds. Some traffic can
  still pass the point.
- It works only while routing is on and the daemon runs.
- It stays in force after a failover or a restart of the helper.
- While a password question for another change is open, a stop waits for it.

## Versions and upgrades

| Interface | Version |
| --- | --- |
| Configuration file | schema version 4 |
| Application ↔ daemon | IPC protocol 5 |
| Daemon ↔ helper | runtime protocol 3 |
| Helper state | helper journal version 3 |

Upgrade all programs together; the package does this. Otherwise:

| Code | Meaning | What to do |
| --- | --- | --- |
| `IPC_UNSUPPORTED_PROTOCOL_VERSION` | The window or command line does not match the daemon | Install one version, then reopen RouteLane |
| `DAEMON_HELPER_PROTOCOL_MISMATCH` | The daemon does not match the helper; nothing was changed | Install one version |
| `DAEMON_LEGACY_CLEANUP_REQUIRED` | State from an old version remains | Turn routing off, then enable it again |

An upgrade while routing is on keeps the active plan.

## Known limits

- RouteLane verifies its own routing, not that a site loads.
- `*.example.com` rules, service packs, and Flatpak or Snap programs are not
  supported yet.
- Sites on the same shared address can follow the same rule.
- Open security risks and unfinished checks are listed in
  [handoff.md](handoff.md), section 8, and in
  [Release status](development.md#release-status).
