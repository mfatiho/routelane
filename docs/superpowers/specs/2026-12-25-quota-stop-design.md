# Stop a connection before its quota is exceeded

Date: 25 Dec 2026. Status: **approach 1 approved by the user**.

## Intent

The user's metered connection (VINN) has a monthly quota. Today RouteLane only
notifies. The user wants **one setting for the whole connection**, not one per
rule, so that the quota is stopped **before** it is exceeded.

## Facts that shape it

- The operator counts everything the card carries, and so does RouteLane's
  quota (`/sys/class/net/*/statistics`).
- The daemon samples every 30 seconds. At 100 Mbit/s that is about 375 MB, too
  coarse to stop in time.
- A connection's "if it goes down" policy may send its rules to the primary.
  Treating a full quota as "down" would then move private sites to the other
  network. A quota stop must therefore block, whatever that policy says.
- Traffic outside the rules can also use the connection: as an approved backup,
  or as the system's own fallback when the other cable is unplugged.
- Only the root helper changes the kernel, and it asks for a password unless
  the authorized profile already allows the change.

## Approaches

1. **The daemon measures, the helper stops the connection (recommended).** The
   authorized profile lists the connections that may be stopped. The helper
   adds one drop rule for traffic that leaves by that interface. Needs quicker
   sampling near the limit; can overshoot by a few seconds of traffic.
2. **A kernel quota in the nftables table.** Exact to the packet and works
   without the daemon. But counters inside the table collide with the ownership
   seal, are lost with every replacement, count only what RouteLane's hooks
   see, and a monthly reset needs the helper anyway. Too much risk in the most
   sensitive code for a few megabytes.
3. **Apply an ordinary changed profile at the limit.** No helper change, but it
   asks for a password at that moment; with nobody at the computer nothing
   stops.

## Behaviour

- The connection's quota window gets one switch, **"Stop the connection before
  the quota is full"**, and a stop point in percent (default **95**, 50–100).
  The operator's count can differ from ours; the rest is the margin.
- The switch changes the profile, so the next activation explains it and asks
  for approval once. Off by default. It needs a quota.
- At the stop point **everything** that would leave by that connection is
  dropped: its rules, open transfers, its use as primary or backup, and system
  traffic outside the rules. Nothing moves to another connection.
- The connection's own local network stays reachable (the modem's page and its
  DNS, DHCP). Other connections are untouched.
- When the period renews, the quota is raised or the user corrects the used
  amount, the connection opens again by itself.
- **"Use anyway in this period"** lifts the stop until the period ends.
- Overview, the tray, notifications and `routelanectl status` say that the
  quota stopped the connection, and until when. The event history records it.

## Boundaries

- New optional field `routing.quota_stop`: a list of lane IDs, omitted when
  empty. Quota numbers stay in `usage-settings.json`; the helper never needs
  them. Config schema 4 and journal version stay.
- One new helper method, `SetStoppedConnections`, without a password question.
  It follows the rules of `ExtendAddresses`: caller's UID from the bus,
  `caller_turn`, the owner of the armed grant, the expected generation, and
  only lanes that the authorized profile lists. It can only drop traffic or
  return to the authorized policy. It gets an entry in
  `tests/security_contract.rs`.
- The rule lives in the existing `egress_guard` chain of `inet routelane`,
  matches the interface of the authorized identity, and is part of the sealed
  plan and the journal. It survives failover, a helper restart and an upgrade.
- A new activation keeps an existing stop; otherwise the daemon stops the
  connection right after the activation.
- Sampling: every 30 s as today; every 2 s once the connection is within
  4 GB of its stop point (1 Gbit/s for 30 s). A failed stop is reported and retried.

## Limits

- It protects only while a RouteLane profile is active. Turning routing off or
  restarting the computer opens the connection until the next activation.
- If the daemon is not running, nothing is measured and no new stop happens; an
  existing stop stays.
- While a password question for another change is open, a stop waits for it.
- A sender may keep sending for a moment after the stop; that still counts.
- Devices that share the modem without this computer are not counted.

## Tests

- Domain: field validation, unknown lane refused, omitted when empty.
- Usage: stop point, renewal, correction, override, quick sampling window.
- Helper: every refusal (foreign UID, unlisted lane, stale generation, no armed
  runtime), stop survives refresh and restart, rollback on failure.
- Daemon and UI: disclosure, status, events, both languages.
- Kernel, in an approved disposable VM: an open TCP transfer stops, rules do not
  move to the other connection, a failover does not reopen it, the local network
  stays reachable, release restores traffic, forwarded traffic is stopped too.
