<p align="center">
  <img src="data/icons/hicolor/scalable/apps/io.github.routelane.svg" width="96" alt="RouteLane icon">
</p>

<h1 align="center">RouteLane</h1>

<p align="center">
  Choose which internet connection each site and application uses.<br>
  <strong>English</strong> · <a href="README.tr.md">Türkçe</a>
</p>

RouteLane is a Linux desktop application for computers with more than one
connection: Ethernet, Wi-Fi, a phone or USB modem, a VPN. You decide what goes
where. Everything else keeps working as before.

![RouteLane connections page](docs/screenshots/en/connections.png)

## What it does

- **Send a site or program through one connection.** For example, a work site
  over the VPN and the rest over Ethernet.
- **Switch to a backup.** When the primary connection goes down, traffic that
  uses it moves to a backup you approved, and returns later.
- **Protect a limited data plan.** See usage per connection, get a warning, or
  stop the connection before its quota is full.
- **Block a site or network.**
- **Check a site.** See which connection it uses, and why.
- **Keep it local.** No account and no RouteLane server. Settings, usage and
  history stay on your computer.

## Install

There is no published release yet, so RouteLane is built from source. You need
Ubuntu, Debian or Fedora and [Rust](https://rustup.rs) 1.87 or newer.

```bash
git clone https://github.com/mfatiho/routelane.git
cd routelane
./scripts/install-from-source.sh
```

The script asks before it installs anything. Run it as your normal user, not
with `sudo`.

- Other options and manual build steps:
  [Build and install](docs/development.md#build-and-install)
- Flatpak and Snap packages of RouteLane are not supported.

## First steps

1. Open RouteLane and go to **Connections** → **Add connection**. Add each
   connection you want to use.
2. Go to **Rules** → **Add rule**. Enter a site and choose its connection.
3. Select **Enable**. Review what will change and enter your password if asked.
4. Press **Ctrl+K** and enter the site to check the result.

The [user guide](docs/user-guide.md) explains every page.

## Good to know

- A rule covers one exact name. `example.com` does not include
  `files.example.com`.
- Failover reacts to a lost link, address or default route. It does not notice
  that the provider is down while the cable is still connected.
- A Flatpak or Snap program cannot be assigned to a connection yet. Site rules
  still apply to it.
- RouteLane checks its own routing. It cannot show that a site loads.

## Project status

RouteLane is in development (version 0.1). Not every supported system has been
tested yet:

| System | Status |
| --- | --- |
| Ubuntu 24.04, x86_64 | Current features tested in a virtual machine |
| Ubuntu 22.04 and 26.04, x86_64 | Only primary/backup switching tested, on an earlier version |
| Debian 12/13, Fedora 43/44, all aarch64 | Not tested yet |

Details and open points: [Release status](docs/development.md#release-status).

## Documentation

| I want to… | Read |
| --- | --- |
| Use the application | [User guide](docs/user-guide.md) · [Türkçe kılavuz](docs/kullanim-kilavuzu.md) |
| Use the terminal or write a configuration file | [Command line](docs/cli.md) |
| Understand how it works and what it may change | [Architecture and security](docs/architecture.md) |
| Build, test or package it | [Development](docs/development.md) |
| See everything | [All documents](docs/README.md) |

## License

GNU General Public License version 3 only (`GPL-3.0-only`). See
[LICENSE](LICENSE).
