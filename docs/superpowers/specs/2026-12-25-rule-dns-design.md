# DNS of routed sites through the rule's own connection

Date: 25 Dec 2026. Status: **approach 1 and its DNS exception approved by the
user; implemented**. Verified against a real systemd-resolved on Ubuntu 24.04
x86_64 in a disposable VM (`tests/root/rule_dns_acceptance.sh`); other
distributions are NOT VERIFIED.

Settled while implementing: the receipt is a file of its own beside the kernel
journal; the daemon asks the rule's connection directly, so names need not be
installed before the preview; the default-route value that RouteLane sets
explicitly equals the one in effect and stays after cleanup, because
systemd-resolved can only clear it together with the connection's other DNS
settings; and the site check asks only the rule's connection too.

## Why

A rule sends a site's traffic through the chosen connection, but the question
"what is the address of this site?" still goes to every connection's DNS
servers. Measured on the user's computer: 22 of 24 routed names were answered
through Ethernet, although their rules name VINN. Whoever runs the Ethernet DNS
sees which sites are visited. The two DNS servers also disagree for some names
(one returns a block page), which caused the recurring DNS warnings.

## Goal

For every site with a Route or Direct rule, ask only the DNS servers of the
connection that carries the rule.

Not a goal: hiding names from the chosen connection's own operator, handling
DNS inside a browser (DoH), names without a rule, `*.site.com` rules.

## Boundary that needs approval

Today's invariant is "never rewrite the OS DNS". This feature needs one narrow
exception:

- RouteLane never adds, removes or changes a DNS **server**, `/etc/resolv.conf`,
  or a saved NetworkManager connection.
- It may add **route-only names** of approved rules to the connection those
  rules use, in systemd-resolved's runtime state, and remove exactly those.
- Off by default; turning it on is part of the profile and needs the normal
  preview and authorization.

## Approaches

1. **Route-only names in systemd-resolved (recommended).** `SetLinkDomains`
   with `~site.example` on the rule's connection. systemd-resolved then asks
   only that connection for the name. Small, uses the system's own mechanism,
   gone after a reboot. Weakness: names fall back to the other connection while
   the rule's connection is absent, and NetworkManager may overwrite the list.
2. Store the names in the NetworkManager connection (`ipv4.dns-search`).
   Survives reconnects, but edits the user's saved network settings, stays
   behind after a removal, and does not cover other network managers.
3. A RouteLane DNS forwarder on its own virtual link. Can refuse names while
   the connection is absent, so nothing leaks. Much larger: a DNS server to
   maintain, and every routed site stops working if it fails. Possible later
   on top of the same setting.

## Design (approach 1)

- `RoutingPolicy.rule_dns: bool`, omitted when false, like
  `automatic_addresses`: old configurations, hashes and journals are unchanged.
- **Who:** the root helper, from its own journaled, authorized profile. There is
  no call that accepts a name, a server or an interface from a client.
- **Which names:** enabled, any-source `Domain` rules. Route uses the rule's
  effective lane, Direct the effective primary. Block rules are left alone. If
  a name occurs twice, the first matching rule decides, as for traffic.
  Refused: names with one label, and names inside a domain that another
  connection declares as its own (an internal company domain must keep working).
- **Subdomains:** systemd-resolved matches by suffix, so `site.example` also
  covers `www.site.example`. Only the question moves; traffic still needs a rule.
- **Default DNS:** adding a route-only name can silently stop a link from being
  a default DNS route. Names without a rule would then have no DNS when the
  other connection fails. The helper therefore records the effective
  `DefaultRoute` value first and sets the same value explicitly.
- **Order:** journal the intended names, read the link's current list, write
  current plus ours, read back, then resolve the rule addresses through that
  connection, then activate the rules. A failure undoes the names and leaves
  the previous policy active.
- **Cleanup:** read the current list and remove only names in the receipt that
  were not there before. A list that somebody changed meanwhile keeps the
  foreign entries. An interface with another identity is not touched.
- **NetworkManager overwrites:** compare on every kernel event and every 60
  seconds, and add missing names again. Names may leak in between; this window
  must be measured in the VM.
- **Failover:** when a rule's effective lane changes, its names move with it.
- **Preview and status:** the preview lists the names and their connection. A
  missing name is a warning, never "protected".
- **Unavailable** (switch insensitive, with the reason): no systemd-resolved,
  programs do not use its stub resolver, the link belongs to systemd-networkd
  (it refuses such changes), or the connection has no DNS server.

## What stays open

- While the rule's connection is **absent**, systemd-resolved forgets its names
  and asks the remaining connection. With "block" chosen the site stays blocked,
  but its name can still be asked through the other connection. With the primary
  or a backup chosen, traffic goes there anyway.
- Browsers with their own secure DNS and programs that contact a DNS server
  directly are not covered.
- The chosen connection's operator sees the names instead.

## Tests

- Rootless, failing first: name selection, refusals, merge with foreign names,
  exact removal, default-route value, journal and rollback order, unchanged hash
  when off, daemon preview and warning, UI switch and disclosure.
- Disposable VM, separately approved: two links with different DNS servers that
  log queries. Assert that a routed name reaches only the rule's server, that an
  unrouted name still resolves with either link down, that a NetworkManager
  reconnect and DHCP renewal are repaired and how long that takes, that caches
  do not return the old answer, that `UsePrimary` does not reject the query, and
  that cleanup restores the exact previous lists.
- Ubuntu, Debian and Fedora separately; Debian often has no systemd-resolved.
