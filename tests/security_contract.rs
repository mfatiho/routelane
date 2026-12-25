//! Keeps the permanent security rules in `AGENTS.md` enforceable: a new way
//! into the root helper has to be reviewed here before the suite passes.

use std::collections::BTreeSet;

fn read(path: &str) -> String {
    std::fs::read_to_string(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// `(name, body)` of every method in the helper's D-Bus interfaces.
fn bus_methods(source: &str) -> Vec<(String, String)> {
    source
        .split("#[zbus::interface(")
        .skip(1)
        .flat_map(|interface| {
            let end = interface.find("\n}\n").expect("end of the interface");
            interface[..end]
                .split("    async fn ")
                .skip(1)
                .map(|method| {
                    let name = method.split('(').next().unwrap();
                    (name.to_owned(), method.to_owned())
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_helper_method_asks_for_authorization_or_is_reviewed_here() {
    // Reviewed: a constant; a signal without policy details; a response cut to
    // what the caller may see; an addition only the grant's owner may ask for,
    // inside the limits of `address_extension`; and a stop or its end, only for
    // the grant's owner and the connections that the authorized profile lists.
    let without_question = [
        "get_runtime_protocol",
        "runtime_changed",
        "inspect",
        "extend_addresses",
        "set_stopped_connections",
    ];
    let authorizing = [
        "self.core\n            .authorize_mutation(sender)",
        "self.activate(",
        ".restore_runtime(sender,",
        ".cleanup(header.sender()",
        ".restore_plan(\n                header.sender()",
    ];
    let methods = bus_methods(&read("src/bin/routelane_helper.rs"));
    assert!(methods.len() >= 14, "found only {}", methods.len());
    for (name, body) in &methods {
        let asks = authorizing.iter().any(|call| body.contains(call));
        assert_ne!(
            asks,
            without_question.contains(&name.as_str()),
            "{name} must ask Polkit, or be reviewed and listed here"
        );
    }
    let names = methods
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<BTreeSet<_>>();
    assert!(without_question.iter().all(|name| names.contains(name)));
}

#[test]
fn the_service_authorizes_every_call_that_names_a_sender() {
    let source = read("src/backend/privileged.rs");
    let service = source
        .split("impl<A, B> PrivilegedService<A, B>")
        .nth(1)
        .unwrap();
    let service = &service[..service.find("\n}\n").unwrap()];
    let mut checked = 0;
    for method in service.split("    pub async fn ").skip(1) {
        let (signature, body) = method.split_once(" {\n").unwrap();
        if signature.contains("sender: Option<&str>") {
            checked += 1;
            assert!(
                body.contains("self.authorize(sender).await"),
                "{signature} ignores its sender"
            );
        }
    }
    assert!(checked >= 7, "checked only {checked}");
}

#[test]
fn known_vulnerable_dependencies_fail_ci_on_every_change_and_weekly() {
    let workflow = read(".github/workflows/security.yml");
    for part in ["push:", "pull_request:", "schedule:", "cargo audit"] {
        assert!(workflow.contains(part), "{part}");
    }
    for silencer in ["continue-on-error", "|| true", "--ignore"] {
        assert!(!workflow.contains(silencer), "{silencer}");
    }
}

#[test]
fn the_permanent_security_rules_stay_in_the_guidelines() {
    let guidelines = read("AGENTS.md");
    for part in [
        "## Permanent Security Rules",
        "tests/security_contract.rs",
        "cargo audit",
        "Never report that all vulnerabilities are closed",
    ] {
        assert!(guidelines.contains(part), "{part}");
    }
}

/// The approved DNS exception covers names on a connection, nothing else.
#[test]
fn dns_access_stays_limited_to_the_names_of_a_connection() {
    let calls = read("src/dns/links.rs");
    let calls = calls.split("mod tests").next().unwrap();
    for allowed in ["\"SetLinkDomains\"", "\"SetLinkDefaultRoute\""] {
        assert_eq!(calls.matches(allowed).count(), 1, "{allowed}");
    }
    assert_eq!(calls.matches("\"SetLink").count(), 2);
    for source in [
        "src/dns/links.rs",
        "src/dns/resolved.rs",
        "src/backend/rule_dns.rs",
    ] {
        let source = read(source);
        for forbidden in ["SetLinkDNS", "RevertLink", "SetDNS", "SetDomains"] {
            assert!(!source.contains(forbidden), "{forbidden}");
        }
    }
    // Only the owner of the receipt writes.
    for reader in ["src/daemon/service.rs", "src/dns/resolved.rs"] {
        let source = read(reader);
        assert!(!source.contains("links::set_domains"), "{reader}");
        assert!(!source.contains("links::keep_default_route"), "{reader}");
    }
}
