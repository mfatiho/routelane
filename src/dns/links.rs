//! Which connection systemd-resolved asks for which names.
//!
//! systemd-resolved sends a query to the connection whose domain matches the
//! name best, and to every default connection when none matches.

use std::collections::BTreeSet;
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.resolve1";
const PATH: &str = "/org/freedesktop/resolve1";
const MANAGER: &str = "org.freedesktop.resolve1.Manager";
const LINK: &str = "org.freedesktop.resolve1.Link";
/// The helper asks while it holds its state lock.
const CALL_TIMEOUT: Duration = Duration::from_secs(2);
/// The local addresses where systemd-resolved serves other programs.
const STUB_ADDRESSES: [&str; 2] = ["127.0.0.53", "127.0.0.54"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsDomain {
    /// 0 is the computer-wide configuration.
    pub ifindex: u32,
    pub name: String,
    /// Selects the connection only; otherwise it also completes short names.
    pub route_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DnsLinks {
    pub domains: Vec<DnsDomain>,
    /// Interfaces that have a DNS server.
    pub servers: BTreeSet<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkDnsError {
    /// systemd-resolved is not running.
    Unavailable,
    /// systemd-networkd owns the connection's DNS settings.
    Managed,
    /// The interface is gone or is another device now.
    Missing,
    Failed(String),
}

impl std::fmt::Display for LinkDnsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => formatter.write_str("systemd-resolved is not available"),
            Self::Managed => formatter.write_str("systemd-networkd manages this connection's DNS"),
            Self::Missing => formatter.write_str("the interface is gone"),
            Self::Failed(reason) => formatter.write_str(reason),
        }
    }
}

impl DnsLinks {
    /// Whether `name` lies in a domain that another connection, or the whole
    /// computer, declares as its own: a company network's internal name must
    /// not be asked elsewhere. The catch-all domain declares nothing.
    pub fn belongs_elsewhere(&self, name: &str, ifindex: u32) -> bool {
        self.domains
            .iter()
            .filter(|domain| domain.ifindex != ifindex)
            .any(|domain| is_within(name, &domain.name))
    }
}

fn is_within(name: &str, domain: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    !domain.is_empty()
        && name
            .strip_suffix(&domain)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// Whether the programs on this computer ask systemd-resolved, judged by the
/// content of `/etc/resolv.conf`.
pub fn uses_local_resolver(resolv_conf: &str) -> bool {
    let mut servers = resolv_conf
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("nameserver"))
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim)
        .peekable();
    servers.peek().is_some() && servers.all(|server| STUB_ADDRESSES.contains(&server))
}

/// `uses_local_resolver` for this computer.
pub fn programs_use_local_resolver() -> bool {
    std::fs::read_to_string("/etc/resolv.conf").is_ok_and(|text| uses_local_resolver(&text))
}

pub(crate) async fn connect() -> Result<zbus::Connection, LinkDnsError> {
    match tokio::time::timeout(CALL_TIMEOUT, zbus::Connection::system()).await {
        Ok(result) => result.map_err(|error| LinkDnsError::Failed(error.to_string())),
        Err(_) => Err(LinkDnsError::Failed("the system bus did not answer".into())),
    }
}

/// Reads every connection's domains and servers. Needs no privilege.
pub async fn read(connection: &zbus::Connection) -> Result<DnsLinks, LinkDnsError> {
    // `(interface, domain, route only)` and `(interface, family, address)`.
    let domains: Vec<(i32, String, bool)> = property(connection, PATH, MANAGER, "Domains").await?;
    let servers: Vec<(i32, i32, Vec<u8>)> = property(connection, PATH, MANAGER, "DNS").await?;
    Ok(DnsLinks {
        domains: domains
            .into_iter()
            .filter_map(|(ifindex, name, route_only)| {
                Some(DnsDomain {
                    ifindex: ifindex.try_into().ok()?,
                    name,
                    route_only,
                })
            })
            .collect(),
        servers: servers
            .into_iter()
            .filter_map(|(ifindex, ..)| ifindex.try_into().ok())
            .filter(|ifindex| *ifindex != 0)
            .collect(),
    })
}

/// Whether names that match no domain are asked on this connection.
pub(crate) async fn is_default_route(
    connection: &zbus::Connection,
    ifindex: u32,
) -> Result<bool, LinkDnsError> {
    let reply = call(connection, PATH, MANAGER, "GetLink", &(index(ifindex)?,)).await?;
    let link: zbus::zvariant::OwnedObjectPath = body(&reply)?;
    property(connection, link.as_str(), LINK, "DefaultRoute").await
}

pub(crate) async fn keep_default_route(
    connection: &zbus::Connection,
    ifindex: u32,
) -> Result<(), LinkDnsError> {
    let arguments = (index(ifindex)?, true);
    call(connection, PATH, MANAGER, "SetLinkDefaultRoute", &arguments)
        .await
        .map(drop)
}

pub(crate) async fn set_domains(
    connection: &zbus::Connection,
    ifindex: u32,
    domains: &[(String, bool)],
) -> Result<(), LinkDnsError> {
    let arguments = (index(ifindex)?, domains);
    call(connection, PATH, MANAGER, "SetLinkDomains", &arguments)
        .await
        .map(drop)
}

/// systemd-resolved takes 0 as "every connection", which is never meant here.
fn index(ifindex: u32) -> Result<i32, LinkDnsError> {
    i32::try_from(ifindex)
        .ok()
        .filter(|index| *index > 0)
        .ok_or_else(|| LinkDnsError::Failed("invalid interface index".into()))
}

async fn property<T>(
    connection: &zbus::Connection,
    path: &str,
    interface: &str,
    name: &str,
) -> Result<T, LinkDnsError>
where
    T: TryFrom<zbus::zvariant::OwnedValue>,
    T::Error: std::fmt::Display,
{
    let properties = "org.freedesktop.DBus.Properties";
    let reply = call(connection, path, properties, "Get", &(interface, name)).await?;
    T::try_from(body::<zbus::zvariant::OwnedValue>(&reply)?)
        .map_err(|error| LinkDnsError::Failed(format!("read {name}: {error}")))
}

fn body<T>(reply: &zbus::Message) -> Result<T, LinkDnsError>
where
    T: serde::de::DeserializeOwned + zbus::zvariant::Type,
{
    reply
        .body()
        .deserialize()
        .map_err(|error| LinkDnsError::Failed(error.to_string()))
}

async fn call<B>(
    connection: &zbus::Connection,
    path: &str,
    interface: &str,
    method: &str,
    arguments: &B,
) -> Result<zbus::Message, LinkDnsError>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let request = connection.call_method(Some(SERVICE), path, Some(interface), method, arguments);
    match tokio::time::timeout(CALL_TIMEOUT, request).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(classify(error)),
        Err(_) => Err(LinkDnsError::Failed(format!(
            "systemd-resolved did not answer {method}"
        ))),
    }
}

fn classify(error: zbus::Error) -> LinkDnsError {
    if let zbus::Error::MethodError(name, _, _) = &error {
        match name.as_str() {
            "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.systemd1.NoSuchUnit"
            | "org.freedesktop.systemd1.UnitMasked" => return LinkDnsError::Unavailable,
            "org.freedesktop.resolve1.LinkBusy" => return LinkDnsError::Managed,
            _ => {}
        }
    }
    LinkDnsError::Failed(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domain(ifindex: u32, name: &str) -> DnsDomain {
        DnsDomain {
            ifindex,
            name: name.into(),
            route_only: false,
        }
    }

    #[test]
    fn a_name_inside_another_connections_domain_belongs_there() {
        let links = DnsLinks {
            domains: vec![
                domain(2, "Corp.Example."),
                domain(3, "vinn.example"),
                domain(0, "global.example"),
                domain(4, "."),
            ],
            servers: BTreeSet::new(),
        };
        for (name, elsewhere) in [
            ("corp.example", true),
            ("wiki.corp.example", true),
            ("notcorp.example", false),
            ("host.global.example", true),
            ("www.vinn.example", false),
            ("site.example", false),
        ] {
            assert_eq!(links.belongs_elsewhere(name, 3), elsewhere, "{name}");
        }
    }

    #[test]
    fn only_the_local_stub_as_every_server_counts() {
        for (text, local) in [
            ("nameserver 127.0.0.53\noptions edns0\nsearch a.b\n", true),
            ("# nameserver 1.1.1.1\n nameserver\t127.0.0.54\n", true),
            ("nameserver 127.0.0.53\nnameserver 192.0.2.1\n", false),
            ("nameserver 192.0.2.1\n", false),
            ("", false),
        ] {
            assert_eq!(uses_local_resolver(text), local, "{text:?}");
        }
    }

    /// The part of systemd-resolved's bus interface that is used here.
    struct Manager(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    #[derive(zbus::DBusError, Debug)]
    #[zbus(prefix = "org.freedesktop.resolve1")]
    enum ManagerError {
        LinkBusy(String),
    }

    #[zbus::interface(name = "org.freedesktop.resolve1.Manager")]
    impl Manager {
        #[zbus(property)]
        fn domains(&self) -> Vec<(i32, String, bool)> {
            vec![(2, "corp.example".into(), false), (0, ".".into(), true)]
        }
        #[zbus(property, name = "DNS")]
        fn dns(&self) -> Vec<(i32, i32, Vec<u8>)> {
            vec![(3, libc::AF_INET, vec![192, 0, 2, 1]), (0, 2, vec![])]
        }
        fn get_link(&self, ifindex: i32) -> zbus::zvariant::OwnedObjectPath {
            let path = format!("/org/freedesktop/resolve1/link/_3{ifindex}");
            path.try_into().unwrap()
        }
        fn set_link_domains(
            &self,
            ifindex: i32,
            domains: Vec<(String, bool)>,
        ) -> Result<(), ManagerError> {
            if ifindex == 9 {
                return Err(ManagerError::LinkBusy("managed".into()));
            }
            let mut log = self.0.lock().unwrap();
            log.push(format!("domains {ifindex} {domains:?}"));
            Ok(())
        }
        fn set_link_default_route(&self, ifindex: i32, enable: bool) {
            let mut log = self.0.lock().unwrap();
            log.push(format!("default {ifindex} {enable}"));
        }
    }

    struct Link;

    #[zbus::interface(name = "org.freedesktop.resolve1.Link")]
    impl Link {
        #[zbus(property)]
        fn default_route(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn the_calls_match_the_resolver_interface() {
        let log = std::sync::Arc::default();
        let (server, client) = tokio::net::UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let server = zbus::connection::Builder::unix_stream(server)
            .server(guid)
            .unwrap()
            .p2p()
            .serve_at(PATH, Manager(std::sync::Arc::clone(&log)))
            .unwrap()
            .serve_at("/org/freedesktop/resolve1/link/_33", Link)
            .unwrap()
            .build();
        let client = zbus::connection::Builder::unix_stream(client).p2p().build();
        let (_server, client) = tokio::try_join!(server, client).unwrap();

        let links = read(&client).await.unwrap();
        assert_eq!(links.servers, [3].into());
        assert!(links.belongs_elsewhere("wiki.corp.example", 3));
        assert!(!links.belongs_elsewhere("site.example", 3));

        assert_eq!(is_default_route(&client, 3).await, Ok(true));
        keep_default_route(&client, 3).await.unwrap();
        let domains = [("site.example".to_owned(), true)];
        set_domains(&client, 3, &domains).await.unwrap();
        assert_eq!(
            *log.lock().unwrap(),
            ["default 3 true", "domains 3 [(\"site.example\", true)]"]
        );
        assert_eq!(
            set_domains(&client, 9, &domains).await,
            Err(LinkDnsError::Managed)
        );
        // 0 would mean every connection.
        assert!(set_domains(&client, 0, &domains).await.is_err());
        assert_eq!(log.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    #[ignore = "reads this computer's systemd-resolved; changes nothing"]
    async fn this_computers_resolver_can_be_read() {
        let connection = connect().await.unwrap();
        let links = read(&connection).await.unwrap();
        for ifindex in &links.servers {
            is_default_route(&connection, *ifindex).await.unwrap();
        }
        println!("{links:?} stub={}", programs_use_local_resolver());
    }
}
