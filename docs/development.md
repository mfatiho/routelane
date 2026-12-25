# Development

Build, test and package RouteLane. Coding and security rules are in
[AGENTS.md](../AGENTS.md); the structure is explained in
[Architecture and security](architecture.md).

**On this page:** [Build and install](#build-and-install) ·
[Test](#test) · [Package](#package) · [Release status](#release-status)

## Build and install

```bash
./scripts/install-from-source.sh
```

The script finds missing build packages, asks before installing them, builds a
native `.deb` or `.rpm`, asks before installing it, and then runs
`routelanectl doctor`. Only package manager commands use `sudo`.

| Option | Effect |
| --- | --- |
| `--yes` | Accept the installation questions |
| `--dry-run` | Show the plan without building or installing |
| `--skip-deps` | Skip the build-package check |
| `--build-only` | Build the package without installing it |
| `--help` | Show help |

It needs Rust **1.87** or newer and never installs Rust for you:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# Open a new terminal, then:
rustup update stable
```

### Manual build

**1. Install the build packages.**

```bash
# Ubuntu, Debian
sudo apt-get update && sudo apt-get install -y build-essential pkg-config libgtk-4-dev libadwaita-1-dev
# Fedora
sudo dnf install -y gcc pkgconf-pkg-config gtk4-devel libadwaita-devel rpm-build
```

**2. Build the package.** The last line prints the path of the new file under
`dist/`.

```bash
./packaging/deb/build-deb.sh    # Ubuntu, Debian
./packaging/rpm/build-rpm.sh    # Fedora
```

**3. Install it, using that path.**

```bash
sudo apt install /absolute/path/to/package.deb
sudo dnf install /absolute/path/to/package.rpm
```

**4. Check the installation.**

```bash
routelanectl doctor
```

`cargo install`, Flatpak and Snap are not supported: the root helper needs its
fixed path and its D-Bus, systemd and Polkit files.

## Test

Run these before every change is finished. None of them needs root:

```bash
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --features root-integration -- -D warnings
bash scripts/run-gtk-smoke.sh
cargo audit
```

The GTK test opens the real window in a private session, without touching your
desktop or settings. It needs `dbus-run-session` and `gtk4-broadwayd`. Do not
run two at the same time.

### Kernel and system tests

> **Only in a disposable virtual machine.** Never run these on your own
> computer. They need root, change the network and install packages.

| Test | What it covers |
| --- | --- |
| `scripts/run-root-integration.sh` | Kernel routing in isolated network namespaces |
| `tests/root/system_bus_acceptance.sh` | Installed package, D-Bus, Polkit, upgrade |
| `tests/root/rule_dns_acceptance.sh` | Site names with a real systemd-resolved |
| `tests/root/quota_stop_acceptance.sh` | Quota stop with real downloads |

The acceptance scripts refuse to run unless `ROUTELANE_DISPOSABLE_VM` equals
the machine's host name.

**Exit code 77 means "could not run".** Report it as **NOT VERIFIED**, never as
a pass. The same goes for a test that only compiles.

### A crash in the window

Tests cannot catch every crash that needs the live window. Start the
application, repeat the steps, then read:

```bash
journalctl --user -g routelane --since "-10 min"
```

## Package

Both packages install the same files:

| Path | Purpose |
| --- | --- |
| `/usr/bin/routelane`, `routelanectl`, `routelane-daemon` | Application, command line, user service |
| `/usr/lib/routelane/routelane-helper` | Root helper, at a fixed path |
| `/usr/lib/systemd/user/routelane-daemon.service` | User service |
| `/usr/lib/systemd/system/routelane-helper.service` | Helper service |
| `/usr/lib/tmpfiles.d/routelane.conf` | Application group folder |
| `/usr/share/dbus-1/…`, `/usr/share/polkit-1/…` | D-Bus and Polkit files |
| `/usr/share/applications/…`, `/usr/share/icons/…` | Launcher and icons |

`tests/primary_packaging_contract.rs` checks that both stay equal.

**Upgrade:** running services are restarted; active routing and settings are
kept.

**Removal:** turn routing off first. A removal script cannot ask for the
authorization that cleanup needs. If routing was still on, it prints what
remains and the commands to clear it. User settings are never deleted.

## Release status

**The first official release is not ready.** Each cell below must pass kernel,
installation, D-Bus, Polkit, window and rollback tests:
Ubuntu 22.04/24.04/26.04, Debian 12/13 and Fedora 43/44, on x86_64 and aarch64.

As of 25 December 2026:

| Feature | Ubuntu 24.04 x86_64 | Ubuntu 22.04, 26.04 x86_64 | Debian, Fedora, aarch64 |
| --- | --- | --- | --- |
| Primary and backups | PASS | PASS on 15 Oct; 26.04 with intermittent test failures | NOT VERIFIED |
| Rules and unmatched traffic | PASS | NOT VERIFIED | NOT VERIFIED |
| Automatic addresses, site names | PASS | NOT VERIFIED | NOT VERIFIED |
| Quota stop | PASS | NOT VERIFIED | NOT VERIFIED |

These results come from disposable virtual machines. The Fedora package has
only been built, never installed.

**Also NOT VERIFIED on any system:** the interactive password window, the tray
in a real desktop, writing the system priority through a real NetworkManager,
and an independent security review.

Evidence: [handoff](handoff.md) (newest),
[selective routing](selective-routing-verification.md),
[primary and backups](primary-failover-verification.md). Old results are not
proof for today's code; run the tests again.
