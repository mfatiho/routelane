# Command line and configuration

`routelanectl` controls the same user service as the desktop application. It
does not need `sudo`; your system may ask for your password when routing
changes.

**On this page:** [Commands](#commands) · [Apply a profile](#apply-a-profile) ·
[Exit codes](#exit-codes) · [Configuration file](#configuration-file)

## Commands

| Command | What it does |
| --- | --- |
| `routelanectl status [--json]` | Shows the state, the connection in use, stopped connections and sites whose name is not covered |
| `routelanectl explain <site> [--json]` | Shows which connection a site, address or web link uses, and why |
| `routelanectl apply-profile <config.json> […]` | Applies a profile |
| `routelanectl deactivate` | Turns routing off |
| `routelanectl doctor [--json]` | Checks the installation and suggests fixes |

If the service is not running, start it with
`systemctl --user start routelane-daemon.service`.

**Read-only commands.** `status`, `explain` and `doctor` change nothing.
`explain` sends DNS lookups but no traffic to the site. It does not include
application rules or show that the site loads.

## Apply a profile

```text
routelanectl apply-profile <config.json> [--profile <id-or-name>] [--acknowledge-routing-impact]
```

1. The command first asks for a preview. Nothing changes yet.
2. If the preview has something you must know, it prints that and stops with
   exit code 6.
3. Read it, then repeat the command with `--acknowledge-routing-impact`.

This confirmation is needed for a migrated file, for `UsePrimary`, for the
optional automatic settings and for any preview warning.

- `--profile` is required when the file has several profiles.
- Without a preview (`DAEMON_PREVIEW_UNAVAILABLE`) nothing is applied, even with
  the flag.
- A request that times out is reported and never repeated by itself. Run
  `status` before trying again.
- The input file is never changed. A migrated file asks for the flag every time
  until it is saved as schema version 4, for example by opening and saving it in
  the desktop application.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. `doctor` may still report warnings |
| 2 | Invalid command or arguments |
| 3 | Invalid configuration or profile selection |
| 4 | The service could not answer or refused; includes a missing preview and a timeout |
| 5 | `doctor` found at least one failed check |
| 6 | Confirmation needed; nothing was applied |

## Configuration file

The desktop application keeps its settings in
`~/.config/routelane/config.json`, in schema version 4. Loading a file never
turns routing on.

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
          "failure_policy": "Block"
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

A connection is called a *lane* in the file. `failure_policy` is what happens
to its traffic when it is down: `Block`, `Direct` (use the primary connection)
or `Inactive` (its rules stop applying).

### Routing settings

| Field | Required | Values |
| --- | --- | --- |
| `unmatched_traffic` | yes | `PreserveSystem`: other traffic keeps the system's route. `UsePrimary`: it uses the primary connection and its backups |
| `primary` | yes | `"FollowSystemDefault"` or `{"Lane": "<lane-id>"}` |
| `backups` | yes | Lane IDs approved as backups, in order |
| `automatic_failover` | yes | `true` or `false` |
| `automatic_addresses` | no, `false` | Adds new site addresses to their rule |
| `rule_dns` | no, `false` | Asks for a site's name only on its rule's connection |
| `quota_stop` | no, empty | Lane IDs that may be stopped before their quota is full |

Unknown fields are rejected. Quotas are stored separately, in
`usage-settings.json`.

### File requirements

- A regular file that you own, at most 1 MiB, that others cannot write to.
  Symbolic links are rejected.
- The whole document, not a single profile.
- No duplicate rules. Two rules are duplicates when source, target and action
  are equal, even with another ID, priority or state. `10.65.201.25/24` is
  stored as `10.65.201.0/24`.

Files from schema versions 2 and 3 and older ones are migrated when they are
read, without rewriting the file. Rules and connections are kept,
`unmatched_traffic` becomes `PreserveSystem`, and routing stays off.
