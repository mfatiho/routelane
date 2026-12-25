use std::net::IpAddr;

/// Whether `name` is a plain DNS name RouteLane can resolve: no wildcard, no
/// trailing dot, no address-like digits.
pub fn is_domain_name(name: &str) -> bool {
    name.len() <= 253
        && !name.is_empty()
        && !name.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// The site named by what a person pastes: a name, an address or a whole URL.
pub fn parse_host(input: &str) -> Option<String> {
    let input = input.trim();
    if let Ok(address) = input.parse::<IpAddr>() {
        return Some(address.to_string());
    }
    let rest = input.split_once("://").map_or(input, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    if let Some(bracketed) = host.strip_prefix('[') {
        let address = bracketed.split(']').next()?.parse::<IpAddr>().ok()?;
        return Some(address.to_string());
    }
    let host = host.split(':').next()?;
    if let Ok(address) = host.parse::<IpAddr>() {
        return Some(address.to_string());
    }
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    is_domain_name(&host).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_url_name_or_address_gives_its_host() {
        for (input, host) in [
            ("Claude.AI", "claude.ai"),
            (" claude.ai. ", "claude.ai"),
            ("https://chatgpt.com/codex?x=1#top", "chatgpt.com"),
            ("https://user:pw@Example.org:8443/a@b", "example.org"),
            ("example.org:443", "example.org"),
            ("example.org/path", "example.org"),
            ("192.0.2.1", "192.0.2.1"),
            ("http://192.0.2.1:8080/", "192.0.2.1"),
            ("2001:DB8::1", "2001:db8::1"),
            ("https://[2001:db8::1]:443/x", "2001:db8::1"),
        ] {
            assert_eq!(parse_host(input).as_deref(), Some(host), "{input}");
        }
        for input in ["", "https://", "*.example.org", "a..b", "1.2.3", "-a.com"] {
            assert_eq!(parse_host(input), None, "{input}");
        }
    }
}
