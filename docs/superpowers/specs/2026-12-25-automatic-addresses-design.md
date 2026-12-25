# Automatic addresses for sites that have a rule

Date: 25 Dec 2026. Status: boundary approved by the user (option A); built,
real-kernel evidence still open.

## Why

A domain rule routes the addresses its name had when the profile was applied.
Large sites rotate addresses, so the rule slowly stops covering the site and
RouteLane keeps asking for a reapply. The user wants the rule to keep working
after one approval.

## Approved boundary

- Off by default. The switch is part of the profile, so turning it on changes
  the policy and needs the normal preview and Polkit authorization.
- After that, new addresses of sites that already have a rule are added without
  asking.
- Only public addresses, a limited number, only to the connection the rule
  already names. No new rule, no new connection, nothing removed.
- `*.site.com` wildcards (option B) are out of scope.

## Approaches

1. **Narrow helper call that extends an armed policy (chosen).** The grant
   stays bound to exactly what the user approved; additions are kept beside it.
2. Reapply with a cached Polkit approval. Rejected: it would let the daemon
   activate *any* profile without a question.
3. Let the root helper resolve names itself. Rejected: it puts a DNS client in
   the root process and proves no more than the daemon's answer does.

## Design

- `RoutingPolicy.automatic_addresses: bool`, omitted when false. Existing
  configurations, policy hashes and journals keep their exact bytes; schema
  stays 4.
- `Helper2.ExtendAddresses(json)` takes a protocol version, the expected
  generation and addresses per rule ID. It asks for no Polkit authorization;
  instead **all** of these must hold:
  - the bus caller is the UID that owns the grant;
  - the armed profile opted in, the runtime is Armed and proven, and no
    transaction is interrupted;
  - every named rule is an enabled, any-source `Domain` rule whose action is
    Route or Direct. Block rules are never extended: a shared CDN address could
    cut off an unrelated site;
  - at least 30 seconds passed since the last extension; a failure waits longer
    each time.
- An address is skipped, not an error, when it is not a public host address,
  lies in a connected network, belongs to this computer, is named by another
  enabled rule with a different action, exceeds 64 per rule or 512 in total, or
  would make a block ambiguous for an application rule. The daemon keeps
  warning about what was skipped.
- `RuntimeRecord.extended` journals the additions next to the authorized
  `resolutions`. `policy_hash` still covers only the approved part, so the
  grant and the applied profile stay the same, as in a failover. A journaled
  extension without the opt-in freezes the runtime.
- **No interruption.** The normal transition installs a temporary guard that
  rejects managed traffic for a moment. Doing that whenever a site rotates
  would be a recurring outage. When the only difference is the rule list, the
  helper replaces the nftables table in one atomic batch instead. Recovery
  already knows both possible states: the old and the new committed ruleset.
- The daemon's 60-second DNS check sends uncovered addresses, adopts the new
  generation through Inspect, records an `AddressesAdded` event and warns only
  about what is still uncovered.
- A reapply starts again from the approved resolution snapshot, which includes
  the addresses seen since the last apply.

## Accepted risk

The helper cannot verify that an address really belongs to the site: it trusts
the user's own daemon. Another process of the same user could add public
addresses to an existing rule's connection, within the limits above. That is
why the feature is opt-in and why it can neither block, nor add a connection,
nor touch local networks.

## Evidence

Fake-kernel, daemon and GTK tests are rootless. The atomic replacement, live
flows across it and the real bus call are NOT VERIFIED until they run in an
approved disposable VM.
