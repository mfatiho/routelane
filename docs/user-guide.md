# RouteLane user guide

**English** · [Türkçe](kullanim-kilavuzu.md)

**On this page:** [Quick start](#quick-start) · [Pages](#the-five-pages) ·
[Rules](#rules) · [Applications](#applications) ·
[Primary and backups](#primary-connection-and-backups) ·
[Quota](#data-usage-and-quota) · [Check a site](#check-a-site) ·
[Tray and shortcuts](#tray-and-shortcuts) · [Problems](#solving-problems) ·
[Your data](#your-data)

## Quick start

**1. Add your connections.** Open **Connections** → **Add connection**, choose
the network interface and give it a name you recognise, such as "VPN".

**2. Add a rule.** Open **Rules** → **Add rule**, enter a site, address or
network, and choose what happens to it.

**3. Turn routing on.** Select **Enable**. RouteLane first shows anything you
should know about the change. Your system may then ask for your password.

**4. Check it.** Press **Ctrl+K** and enter the site.

Saving and applying are separate. If you change something while routing is on,
select **Reapply** so that it takes effect. Closing the window does not turn
routing off; after a restart of the computer you need to enable it again.

## The five pages

![Overview](screenshots/en/overview.png)

| Page | What you do there |
| --- | --- |
| **Overview** | See whether routing is on, what needs attention and which connection is in use |
| **Rules** | Choose a connection for a site, address or network |
| **Applications** | Choose a connection for a program |
| **Connections** | Add connections, set the primary and backups, see usage and quotas |
| **Events** | See what happened in the last 30 days |

## Rules

A rule has a target and an action.

| Target | Example |
| --- | --- |
| Site | `example.com` |
| IP address | `203.0.113.10` |
| Network | `10.65.201.0/24` |
| Everything | `*` |

| Action | Result |
| --- | --- |
| **Route through a connection** | It uses the connection you choose |
| **Use the primary connection** | It uses the primary connection or its approved backup |
| **Block traffic** | It is not allowed out |

Rules are checked from top to bottom and **the first match applies**. Use the
row menu to move a rule. Traffic that matches no rule keeps the normal system
connection, unless you change the [routing scope](#routing-scope).

### What a site rule covers

- **Only that exact name.** Subdomains, download servers and login pages on
  another name need their own rule. `*.example.com` is not supported yet.
- **Shared addresses too.** Sites on the same server address may follow the
  same rule.
- If a service uses many names, assign the whole
  [application](#applications) instead.

### Two optional switches

They are at the end of the Rules page and are off by default. You approve them
once, when you enable or reapply routing.

**Add new site addresses automatically.** Sites change their addresses. With
this on, new addresses join the site's rule without asking you again. When it is
off, Overview tells you and you select **Reapply**. Block rules are never
extended.

**Ask for a site's name only on its rule's connection.** Normally the other
connection can also see that you looked up the site. With this on, only the
rule's connection is asked. It does not cover:

- a browser that uses its own secure DNS;
- names asked while the rule's connection is down.

Overview lists the sites it could not cover. It needs `systemd-resolved`, the
standard on many distributions; the switch says so when it is not available.

## Applications

Open **Applications** → **Add application**, choose a program and its
connection.

- After you enable or reapply routing, use **Start with this connection** (or
  **Start application**) in the list.
- If the program is already running, choose **Apply to running processes** in
  the row menu. Connections it already opened may not move.
- **The whole program is affected.** All tabs of a browser use the same
  connection.
- An application's connection takes precedence over site routes. Block rules
  still apply.
- Flatpak and Snap programs are not supported yet. Use a version installed on
  the system.

## Connections

![Connections](screenshots/en/connections.png)

### If a connection is lost

Each connection has an **If the connection is lost** setting for the sites and
programs you assigned to it.

| Choice | Result |
| --- | --- |
| **Block assigned traffic** (default) | Nothing leaves another way |
| **Use the primary connection** | Assigned traffic continues on the primary |
| **Deactivate assigned routing** | Its rules stop applying until it returns |

Choose *Block* if the traffic must never use another connection.

### Primary connection and backups

The primary connection is used by "Use the primary connection" rules. Approve
backups in the order you want.

- When the primary is lost, new connections move to the first available backup.
  You are not asked again.
- It returns after the primary has been ready for **5 seconds**.
- Connections that are already open do not move; a call or download may need to
  reconnect.
- With no approved connection available, this traffic is blocked.

RouteLane notices a lost cable, address or default route. It does **not** notice
an outage at your provider while the cable is still connected.

### Routing scope

| Choice | Result |
| --- | --- |
| **Route only matching rules** (default) | Other traffic keeps the normal system connection |
| **Route all traffic** | Other traffic also uses the primary connection and its backups |

"Route all traffic" can use mobile data during an outage, and can affect access
to virtual machines and other VPN software.

### System primary connection

The primary in RouteLane does not change what Linux uses for other traffic. If
the two differ, **Make system primary** can change the system's IPv4 priority.
The change stays after RouteLane closes; **Restore previous priority** undoes
it. It needs NetworkManager 1.44 or newer.
[Technical details (Turkish)](system-primary.md)

## Data usage and quota

![Usage details](screenshots/en/usage.png)

Select a connection to see its usage and charts. The numbers are **everything
that passed through that network interface**, not only RouteLane traffic. They
are approximate, and time when RouteLane was not running is not counted.

### Set a quota

![Quota window](screenshots/en/quota.png)

1. Select the connection, then **Set quota**.
2. Turn on **Use quota limit** and enter the monthly quota and reset day.
3. Set **Used this period** to the number your operator shows.
4. Choose when to be warned (default 80%).

Unless you also turn on the stop below, RouteLane only warns you.

### Stop before the quota is full

Turn on **Stop the connection before the quota is full** in the same window, then
enable or reapply routing. This setting is off by default and you approve it once.

At the stop point (default 95%):

- everything leaving through that connection stops, including open downloads and
  virtual machines;
- nothing moves to another connection;
- its local network, such as the modem's page, stays reachable.

It opens again when a new period starts, when you raise the quota, or when you
select **Use it anyway this period** on Overview.

**Leave a margin.** Usage is read every 2 seconds near the stop point, so a fast
download can pass it a little. The stop works only while routing is on.

## Check a site

Press **Ctrl+K**, enter a name, address or web link and select **Check**. You
see the connection, the rule that decides it, and whether your connections' DNS
servers give different answers.

It answers for **new** connections. Programs under Applications use their own
connection, and the result does not show that the site loads.

## Tray and shortcuts

The tray menu shows the status and lets you turn routing on or off, open a
connection, check a site or add a rule. **Quit interface** closes only the
window; routing keeps running.

The icon appears only if your desktop supports tray icons. GNOME needs an
extension for that.

| Key | Action |
| --- | --- |
| Ctrl+K | Check a site |
| Ctrl+N | Add an item on the current page |
| Ctrl+F | Search |
| Alt+1 … Alt+5 | Go to a page |
| F5 | Refresh the status |
| F10 | Main menu |
| Ctrl+, | Preferences and language |
| Ctrl+? | All shortcuts |
| Esc | Close or cancel |

## Solving problems

| Problem | What to try |
| --- | --- |
| A site ignores its rule | Check it with Ctrl+K. If it asks you to, select **Reapply**. Then reopen the page |
| Part of a site or a download fails | It probably uses another name. Add a rule for that name or assign the application |
| Overview reports a new DNS address | Select **Reapply**, or turn on automatic addresses |
| A saved change does nothing | Saved is not applied: select **Reapply** |
| No password window appears | Your desktop needs a running Polkit agent; most desktops include one |
| A connection is "stopped" | Its quota is nearly full. Raise it, or select **Use it anyway this period** |
| Everything assigned is blocked | The connection is down and set to block. Reconnect it or change **If the connection is lost** |
| Something is wrong with the installation | Run `routelanectl doctor`; it changes nothing and suggests fixes |
| The window closes unexpectedly | Run `journalctl --user -g routelane --since "-10 min"` and include the output in your report |

## Your data

RouteLane has no server and collects nothing. These files are readable only by
you:

| File | Content |
| --- | --- |
| `~/.config/routelane/config.json` | Connections and rules |
| `~/.config/routelane/usage-settings.json` | Quotas |
| `~/.local/state/routelane/usage-v1.json` | Daily usage |
| `~/.local/state/routelane/events-v1.jsonl` | Events: 30 days, at most 5,000 |

You can clear the history on the Events page. It does not contain the addresses
you connect to, but it can name sites that have a rule.

## Uninstall

Turn routing off first, then remove the package:

```bash
routelanectl deactivate
sudo apt remove routelane    # Ubuntu, Debian
sudo dnf remove routelane    # Fedora
```

Your settings stay in the folders above; delete them if you no longer need them.
