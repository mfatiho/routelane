//! Per-interface answers from systemd-resolved, over its public system D-Bus
//! method. Without systemd-resolved there is simply no answer.

use std::net::IpAddr;
use std::time::Duration;

use super::links::{self, LinkDnsError};

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);

/// `(interface index, address family, address bytes)`.
type Answer = (i32, i32, Vec<u8>);

/// Asks every interface's own DNS servers at the same time. The result keeps
/// the order of `interfaces`; an empty entry means no answer.
pub async fn interface_answers(host: &str, interfaces: &[String]) -> Vec<Vec<IpAddr>> {
    let Ok(connection) = zbus::Connection::system().await else {
        return vec![vec![]; interfaces.len()];
    };
    let lookups = interfaces
        .iter()
        .map(|interface| {
            let connection = connection.clone();
            let (host, interface) = (host.to_owned(), interface.clone());
            tokio::spawn(async move {
                tokio::time::timeout(LOOKUP_TIMEOUT, resolve_on(&connection, &host, &interface))
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            })
        })
        .collect::<Vec<_>>();
    let mut answers = Vec::with_capacity(lookups.len());
    for lookup in lookups {
        answers.push(lookup.await.unwrap_or_default());
    }
    answers
}

/// The answer of one interface's DNS servers. `Ok(None)` means that the system
/// must decide: that interface cannot be asked, or the name belongs to another
/// connection's own domain. An unanswered question is an error, so that no
/// caller asks everyone instead. `sites` are names that may already have their
/// own route-only domain.
pub async fn answer_through(
    connection: &zbus::Connection,
    host: &str,
    interface: &str,
    sites: &[String],
) -> Result<Option<Vec<IpAddr>>, LinkDnsError> {
    let mut links = match links::read(connection).await {
        Err(LinkDnsError::Unavailable) => return Ok(None),
        links => links?,
    };
    links
        .domains
        .retain(|domain| !(domain.route_only && sites.contains(&domain.name)));
    let Some(index) = interface_index(interface) else {
        return Ok(None);
    };
    if !links.servers.contains(&index) || links.belongs_elsewhere(host, index) {
        return Ok(None);
    }
    let lookup = resolve_on(connection, host, interface);
    match tokio::time::timeout(LOOKUP_TIMEOUT, lookup).await {
        Ok(Some(addresses)) if !addresses.is_empty() => Ok(Some(addresses)),
        _ => Err(LinkDnsError::Failed(format!(
            "the DNS of {interface} did not resolve '{host}'"
        ))),
    }
}

/// `None` also for index 0, which would ask every interface at once.
fn interface_index(interface: &str) -> Option<u32> {
    let name = std::ffi::CString::new(interface).ok()?;
    // SAFETY: `name` is a valid NUL-terminated string for the whole call.
    match unsafe { libc::if_nametoindex(name.as_ptr()) } {
        0 => None,
        index => Some(index),
    }
}

async fn resolve_on(
    connection: &zbus::Connection,
    host: &str,
    interface: &str,
) -> Option<Vec<IpAddr>> {
    let index = i32::try_from(interface_index(interface)?).ok()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.resolve1"),
            "/org/freedesktop/resolve1",
            Some("org.freedesktop.resolve1.Manager"),
            "ResolveHostname",
            &(index, host, libc::AF_UNSPEC, 0_u64),
        )
        .await
        .ok()?;
    let (answers, _canonical, _flags): (Vec<Answer>, String, u64) =
        reply.body().deserialize().ok()?;
    Some(
        answers
            .into_iter()
            .filter_map(|(_, _, bytes)| address(&bytes))
            .collect(),
    )
}

fn address(bytes: &[u8]) -> Option<IpAddr> {
    if let Ok(v4) = <[u8; 4]>::try_from(bytes) {
        return Some(v4.into());
    }
    <[u8; 16]>::try_from(bytes).ok().map(IpAddr::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolver_bytes_become_addresses_by_length() {
        assert_eq!(address(&[192, 0, 2, 1]), "192.0.2.1".parse().ok());
        let mut v6 = [0; 16];
        v6[15] = 1;
        assert_eq!(address(&v6), "::1".parse().ok());
        assert_eq!(address(&[1, 2, 3]), None);
    }
}
