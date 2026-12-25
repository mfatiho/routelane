use std::os::unix::fs::symlink;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use routelane::backend::{RoutingPreview, RoutingWarning};
use routelane::domain::{HealthState, Profile};
use routelane::health::HealthReport;
use routelane::ipc::{
    read_frame, write_frame, DaemonEnvelope, DaemonRequest, DaemonResponse, DaemonResult,
    DaemonStatus, IpcError,
};
use tempfile::TempDir;
use tokio::net::UnixListener;
use tokio::process::Command;

async fn run_cli(runtime: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_routelanectl"))
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .output()
        .await
        .unwrap()
}

fn write_private(path: &Path, bytes: impl AsRef<[u8]>) {
    std::fs::write(path, bytes).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

async fn serve_once(
    runtime: &Path,
    expected: impl FnOnce(&DaemonRequest) + Send + 'static,
    response: Result<DaemonResult, IpcError>,
) {
    let socket_dir = runtime.join("routelane");
    std::fs::create_dir(&socket_dir).unwrap();
    let listener = UnixListener::bind(socket_dir.join("routelane.sock")).unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request: DaemonEnvelope = read_frame(&mut stream).await.unwrap();
        expected(&request.request);
        let response = match response {
            Ok(result) => DaemonResponse::success(request.request_id, result),
            Err(error) => DaemonResponse::failure(request.request_id, error),
        };
        write_frame(&mut stream, &response).await.unwrap();
    });
}

type Expect = Box<dyn FnOnce(&DaemonRequest) + Send>;

/// Serves `steps` one connection at a time, then waits briefly for one more
/// connection. Returns how many unexpected connections arrived (0 or 1).
async fn serve_sequence(
    runtime: &Path,
    steps: Vec<(Expect, Result<DaemonResult, IpcError>)>,
) -> tokio::task::JoinHandle<usize> {
    let socket_dir = runtime.join("routelane");
    std::fs::create_dir(&socket_dir).unwrap();
    let listener = UnixListener::bind(socket_dir.join("routelane.sock")).unwrap();
    tokio::spawn(async move {
        for (expected, response) in steps {
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
                .await
                .expect("the CLI never made an expected request")
                .unwrap();
            let request: DaemonEnvelope = read_frame(&mut stream).await.unwrap();
            expected(&request.request);
            let response = match response {
                Ok(result) => DaemonResponse::success(request.request_id, result),
                Err(error) => DaemonResponse::failure(request.request_id, error),
            };
            write_frame(&mut stream, &response).await.unwrap();
        }
        usize::from(
            tokio::time::timeout(Duration::from_millis(300), listener.accept())
                .await
                .is_ok(),
        )
    })
}

fn preview_step(
    profile_id: &'static str,
    warnings: Vec<RoutingWarning>,
) -> (Expect, Result<DaemonResult, IpcError>) {
    (
        Box::new(move |request| match request {
            DaemonRequest::PreviewProfile(profile) => {
                assert_eq!(profile.id, profile_id.into());
                assert!(profile.enabled);
            }
            other => panic!("expected a read-only preview first, got {other:?}"),
        }),
        Ok(DaemonResult::Preview(RoutingPreview {
            policy_hash: plan_hash("3"),
            warnings,
        })),
    )
}

fn apply_step(
    profile_id: &'static str,
    generation: u64,
) -> (Expect, Result<DaemonResult, IpcError>) {
    (
        Box::new(move |request| match request {
            DaemonRequest::ApplyPreviewed { profile, .. } => {
                assert_eq!(profile.id, profile_id.into())
            }
            other => panic!("expected ApplyProfile, got {other:?}"),
        }),
        Ok(DaemonResult::Applied(routelane::ipc::ApplyProfileResult {
            generation,
            plan_hash: plan_hash("1"),
        })),
    )
}

fn plan_hash(byte: &str) -> routelane::backend::PlanHash {
    serde_json::from_str(&format!("[{}]", [byte; 32].join(","))).unwrap()
}

/// An explicit current-schema profile: no migration notice.
fn v4_profile_json(mode: &str, rules: &str) -> String {
    format!(
        r#"{{
      "schema_version":4,
      "language":"en",
      "profiles":[{{
        "id":"work","name":"Work","enabled":false,
        "lanes":[{{"id":"vpn","name":"VPN","interface":"wg0","fallback_lane":null,"failure_policy":"Inactive"}}],
        "rules":{rules},
        "routing":{{"unmatched_traffic":"{mode}","primary":"FollowSystemDefault","backups":[],"automatic_failover":true}}
      }}]
    }}"#
    )
}

const LAB_RULE: &str = r#"[{"id":"lab-route","enabled":true,"priority":10,"source":"Any","target":{"Cidr":"10.65.201.0/24"},"action":{"Route":"vpn"}}]"#;

fn lab_warning() -> RoutingWarning {
    RoutingWarning::LocalNetworkRule {
        rule_id: "lab-route".into(),
        network: "10.65.201.0/24".parse().unwrap(),
    }
}

const ACK: &str = "--acknowledge-routing-impact";

fn inactive_status() -> DaemonStatus {
    DaemonStatus {
        generation: 7,
        event_sequence: 0,
        health: HealthReport::inactive(),
        desired_profile_id: None,
        applied_profile_id: None,
        last_error: None,
        primary: Default::default(),
    }
}

fn applied_status() -> DaemonStatus {
    DaemonStatus {
        generation: 7,
        event_sequence: 4,
        health: HealthReport::from_parts(HealthState::Healthy, Default::default(), vec![]),
        desired_profile_id: Some("work".into()),
        applied_profile_id: Some("work".into()),
        last_error: None,
        primary: Default::default(),
    }
}

fn profile_json() -> &'static str {
    r#"{
      "schema_version":2,
      "language":"en",
      "profiles":[{
        "id":"work",
        "name":"Work",
        "enabled":false,
        "lanes":[{
          "id":"vpn",
          "name":"VPN",
          "interface":"wg0",
          "fallback_lane":null,
          "failure_policy":"Inactive"
        }],
        "rules":[]
      }]
    }"#
}

fn multiple_profile_json() -> &'static str {
    r#"{
      "schema_version":2,
      "language":"en",
      "profiles":[
        {"id":"work","name":"Work","enabled":false,"lanes":[],"rules":[]},
        {"id":"privacy","name":"Privacy","enabled":false,"lanes":[],"rules":[]}
      ]
    }"#
}

async fn assert_local_config_error_without_daemon_contact(
    runtime: &TempDir,
    args: &[&str],
) -> std::process::Output {
    let socket_dir = runtime.path().join("routelane");
    std::fs::create_dir(&socket_dir).unwrap();
    let listener = UnixListener::bind(socket_dir.join("routelane.sock")).unwrap();

    let output = tokio::time::timeout(Duration::from_secs(2), run_cli(runtime.path(), args))
        .await
        .expect("local config rejection must not hang");

    assert_eq!(output.status.code(), Some(3));
    assert!(output.stdout.is_empty());
    assert!(
        tokio::time::timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err(),
        "invalid local input must not contact the daemon"
    );
    output
}

#[tokio::test]
async fn duplicate_rule_input_is_rejected_before_daemon_contact() {
    let runtime = TempDir::new().unwrap();
    let path = runtime.path().join("profile.json");
    let mut document: serde_json::Value = serde_json::from_str(profile_json()).unwrap();
    document["profiles"][0]["rules"] = serde_json::json!([
        {"id":"first","priority":10,"enabled":true,"source":"Any","target":{"Cidr":"10.65.201.0/24"},"action":"Block"},
        {"id":"second","priority":20,"enabled":true,"source":"Any","target":{"Cidr":"10.65.201.25/24"},"action":"Block"}
    ]);
    let content = serde_json::to_vec(&document).unwrap();
    write_private(&path, &content);
    let output = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", path.to_str().unwrap()],
    )
    .await;
    assert!(String::from_utf8_lossy(&output.stderr).contains("DuplicateRule"));
    assert_eq!(std::fs::read(path).unwrap(), content);
}

#[tokio::test]
async fn status_json_is_machine_readable_and_keeps_stderr_empty() {
    let runtime = TempDir::new().unwrap();
    serve_once(
        runtime.path(),
        |request| assert_eq!(request, &DaemonRequest::GetStatus),
        Ok(DaemonResult::Status(inactive_status())),
    )
    .await;

    let output = run_cli(runtime.path(), &["status", "--json"]).await;

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["generation"], 7);
    assert_eq!(value["event_sequence"], 0);
    assert_eq!(value["health"]["state"], "Inactive");
}

#[tokio::test]
async fn status_text_is_bounded_and_human_readable() {
    let runtime = TempDir::new().unwrap();
    serve_once(
        runtime.path(),
        |_| {},
        Ok(DaemonResult::Status(applied_status())),
    )
    .await;

    let output = run_cli(runtime.path(), &["status"]).await;

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "state=Healthy generation=7 applied_profile=work\nprimary phase=Inactive\n"
    );
}

#[tokio::test]
async fn status_text_names_sites_whose_name_can_leak() {
    use routelane::backend::{RuleDnsStatus, UncoveredReason, UncoveredSite};
    let runtime = TempDir::new().unwrap();
    let mut status = applied_status();
    status.primary.rule_dns = Some(RuleDnsStatus {
        uncovered: vec![UncoveredSite {
            name: "site.example".into(),
            reason: UncoveredReason::NoServer,
        }],
    });
    serve_once(runtime.path(), |_| {}, Ok(DaemonResult::Status(status))).await;

    let output = run_cli(runtime.path(), &["status"]).await;

    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "state=Healthy generation=7 applied_profile=work\nprimary phase=Inactive\nrule_dns uncovered=site.example reason=NoServer\n"
    );
}

#[tokio::test]
async fn status_text_names_stopped_connections() {
    let runtime = TempDir::new().unwrap();
    let mut status = applied_status();
    status.primary.stopped.insert("vinn".into());
    serve_once(runtime.path(), |_| {}, Ok(DaemonResult::Status(status))).await;
    let output = run_cli(runtime.path(), &["status"]).await;
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "state=Healthy generation=7 applied_profile=work\nprimary phase=Inactive\nquota_stop stopped=vinn\n"
    );
}

#[tokio::test]
async fn status_text_reports_preferred_and_effective_exit_per_family() {
    use routelane::backend::{
        FamilyExit, FamilyPair, PrimaryDecision, RuntimePhase, RuntimeStatus,
    };
    let runtime = TempDir::new().unwrap();
    let mut status = applied_status();
    status.primary = RuntimeStatus {
        generation: 7,
        decision: Some(PrimaryDecision {
            preferred: FamilyPair {
                v4: Some("ethernet".into()),
                v6: None,
            },
            effective: FamilyPair {
                v4: FamilyExit::Lane("vinn".into()),
                v6: FamilyExit::Blocked,
            },
        }),
        phase: RuntimePhase::Armed,
        ..RuntimeStatus::default()
    };
    serve_once(runtime.path(), |_| {}, Ok(DaemonResult::Status(status))).await;

    let output = run_cli(runtime.path(), &["status"]).await;

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "state=Healthy generation=7 applied_profile=work\n\
         primary phase=Armed ipv4=ethernet->vinn ipv6=-->blocked\n\
         note=effective exits follow local link evidence; internet reachability is not verified\n"
    );
}

#[tokio::test]
async fn apply_profile_reads_schema_v2_and_uses_daemon_protocol() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, profile_json());
    // A migrated document needs the acknowledgement (see
    // `migrated_profile_requires_routing_acknowledgement`).
    let server = serve_sequence(
        runtime.path(),
        vec![
            preview_step("work", vec![]),
            (
                Box::new(|request| match request {
                    DaemonRequest::ApplyPreviewed { profile, .. } => {
                        assert_eq!(profile.id, "work".into());
                        assert!(profile.enabled);
                        assert_eq!(profile.lanes[0].interface.as_str(), "wg0");
                    }
                    other => panic!("unexpected request: {other:?}"),
                }),
                Ok(DaemonResult::Applied(routelane::ipc::ApplyProfileResult {
                    generation: 8,
                    plan_hash: plan_hash("1"),
                })),
            ),
        ],
    )
    .await;

    let output = run_cli(
        runtime.path(),
        &["apply-profile", config.to_str().unwrap(), ACK],
    )
    .await;
    assert_eq!(server.await.unwrap(), 0, "one preview, one apply");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "applied generation=8\n"
    );
}

#[tokio::test]
async fn apply_profile_requires_a_selector_for_multiple_profiles_and_selects_by_name() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profiles.json");
    write_private(&config, multiple_profile_json());

    let missing = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", config.to_str().unwrap()],
    )
    .await;
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("--profile"),
        "stderr: {}",
        String::from_utf8_lossy(&missing.stderr)
    );

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let server = serve_sequence(
        runtime.path(),
        vec![preview_step("privacy", vec![]), apply_step("privacy", 9)],
    )
    .await;

    let selected = run_cli(
        runtime.path(),
        &[
            "apply-profile",
            config.to_str().unwrap(),
            ACK,
            "--profile",
            "Privacy",
        ],
    )
    .await;
    assert_eq!(server.await.unwrap(), 0);
    assert!(selected.status.success());
    assert_eq!(
        String::from_utf8(selected.stdout).unwrap(),
        "applied generation=9\n"
    );
}

#[tokio::test]
async fn selector_ambiguity_missing_match_and_semantic_errors_stay_local() {
    let runtime = TempDir::new().unwrap();
    let ambiguous = runtime.path().join("ambiguous.json");
    write_private(
        &ambiguous,
        r#"{"schema_version":2,"language":"en","profiles":[
          {"id":"a","name":"Same","enabled":false,"lanes":[],"rules":[]},
          {"id":"b","name":"Same","enabled":false,"lanes":[],"rules":[]}
        ]}"#,
    );
    let output = assert_local_config_error_without_daemon_contact(
        &runtime,
        &[
            "apply-profile",
            ambiguous.to_str().unwrap(),
            "--profile",
            "Same",
        ],
    )
    .await;
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("duplicate profile name"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let id_name_collision = runtime.path().join("id-name-collision.json");
    write_private(
        &id_name_collision,
        r#"{"schema_version":2,"language":"en","profiles":[
          {"id":"a","name":"Alpha","enabled":false,"lanes":[],"rules":[]},
          {"id":"b","name":"a","enabled":false,"lanes":[],"rules":[]}
        ]}"#,
    );
    let output = assert_local_config_error_without_daemon_contact(
        &runtime,
        &[
            "apply-profile",
            id_name_collision.to_str().unwrap(),
            "--profile",
            "a",
        ],
    )
    .await;
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("ambiguous"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let output = assert_local_config_error_without_daemon_contact(
        &runtime,
        &[
            "apply-profile",
            id_name_collision.to_str().unwrap(),
            "--profile",
            "missing",
        ],
    )
    .await;
    assert!(String::from_utf8_lossy(&output.stderr).contains("not found"));

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let invalid = runtime.path().join("invalid-semantic.json");
    write_private(
        &invalid,
        r#"{"schema_version":2,"language":"en","profiles":[{
          "id":"bad","name":"Bad","enabled":false,
          "lanes":[
            {"id":"dup","name":"A","interface":"wg0","fallback_lane":null,"failure_policy":"Inactive"},
            {"id":"dup","name":"B","interface":"wg1","fallback_lane":null,"failure_policy":"Inactive"}
          ],"rules":[]
        }]}"#,
    );
    let output = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", invalid.to_str().unwrap()],
    )
    .await;
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid profile"));
}

#[tokio::test]
async fn symlink_fifo_and_oversize_config_inputs_are_rejected_without_contact_or_hang() {
    let runtime = TempDir::new().unwrap();
    let target = runtime.path().join("target.json");
    write_private(&target, profile_json());
    let link = runtime.path().join("profile-link.json");
    symlink(&target, &link).unwrap();
    let linked = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", link.to_str().unwrap()],
    )
    .await;
    assert!(String::from_utf8_lossy(&linked.stderr).contains("regular file"));

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let unsafe_mode = runtime.path().join("unsafe-mode.json");
    write_private(&unsafe_mode, profile_json());
    std::fs::set_permissions(&unsafe_mode, std::fs::Permissions::from_mode(0o666)).unwrap();
    let unsafe_result = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", unsafe_mode.to_str().unwrap()],
    )
    .await;
    assert!(String::from_utf8_lossy(&unsafe_result.stderr).contains("permissions"));

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let fifo = runtime.path().join("profile.fifo");
    let fifo_path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo_path.as_ptr(), 0o600) }, 0);
    let fifo_result = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", fifo.to_str().unwrap()],
    )
    .await;
    assert!(String::from_utf8_lossy(&fifo_result.stderr).contains("regular file"));

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let oversize = runtime.path().join("oversize.json");
    write_private(&oversize, vec![b' '; 1_048_577]);
    let large = assert_local_config_error_without_daemon_contact(
        &runtime,
        &["apply-profile", oversize.to_str().unwrap()],
    )
    .await;
    assert!(
        String::from_utf8_lossy(&large.stderr).contains("maximum"),
        "stderr: {}",
        String::from_utf8_lossy(&large.stderr)
    );
}

#[tokio::test]
async fn deactivate_uses_daemon_protocol() {
    let runtime = TempDir::new().unwrap();
    serve_once(
        runtime.path(),
        |request| assert_eq!(request, &DaemonRequest::Deactivate),
        Ok(DaemonResult::Deactivated),
    )
    .await;

    let output = run_cli(runtime.path(), &["deactivate"]).await;

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "deactivated\n");
}

#[tokio::test]
async fn usage_config_and_daemon_failures_have_stable_exit_codes() {
    let runtime = TempDir::new().unwrap();
    let usage = run_cli(runtime.path(), &["unknown"]).await;
    assert_eq!(usage.status.code(), Some(2));
    assert!(usage.stdout.is_empty());
    assert!(String::from_utf8_lossy(&usage.stderr).contains("Usage:"));

    let config = runtime.path().join("broken.json");
    write_private(&config, "{broken");
    let invalid = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;
    assert_eq!(invalid.status.code(), Some(3));
    assert!(invalid.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("configuration is not valid JSON"),
        "stderr: {}",
        String::from_utf8_lossy(&invalid.stderr)
    );

    let disconnected = run_cli(runtime.path(), &["status"]).await;
    assert_eq!(disconnected.status.code(), Some(4));
    assert!(disconnected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&disconnected.stderr).contains("IPC_CONNECT_FAILED"));
    assert!(disconnected.stderr.len() < 1024);
}

#[tokio::test]
async fn an_unresponsive_daemon_times_out_with_a_bounded_error() {
    let runtime = TempDir::new().unwrap();
    let socket_dir = runtime.path().join("routelane");
    std::fs::create_dir(&socket_dir).unwrap();
    let listener = UnixListener::bind(socket_dir.join("routelane.sock")).unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _: DaemonEnvelope = read_frame(&mut stream).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    });

    let output = run_cli(runtime.path(), &["status"]).await;
    server.abort();

    assert_eq!(output.status.code(), Some(4));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("IPC_TIMEOUT"));
    assert!(output.stderr.len() < 1024);
}

#[test]
fn fixtures_encode_the_public_health_and_profile_shapes() {
    assert_eq!(inactive_status().health.state, HealthState::Inactive);
    let document = routelane::config::ConfigDocument::from_json(profile_json())
        .unwrap()
        .into_current()
        .unwrap();
    let profile: &Profile = &document.profiles[0];
    assert_eq!(profile.id, "work".into());
}

#[tokio::test]
async fn doctor_json_lists_every_check_and_only_requests_daemon_status() {
    let runtime = TempDir::new().unwrap();
    serve_once(
        runtime.path(),
        |request| assert_eq!(request, &DaemonRequest::GetStatus),
        Ok(DaemonResult::Status(inactive_status())),
    )
    .await;

    let output = run_cli(runtime.path(), &["doctor", "--json"]).await;
    assert!(matches!(output.status.code(), Some(0 | 5)), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let checks = json.as_array().unwrap();
    assert_eq!(
        checks
            .iter()
            .map(|check| check["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "helper_binary",
            "client_binaries",
            "integration_files",
            "polkit_action",
            "dbus_activation",
            "kernel_tools",
            "cgroup_v2",
            "app_cgroup",
            "user_daemon"
        ]
    );
    for check in checks {
        assert!(matches!(
            check["status"].as_str(),
            Some("PASS" | "WARN" | "FAIL")
        ));
        assert!(check["detail"].is_string());
        if check["status"] == "PASS" {
            assert!(check["hint"].is_null());
        } else {
            assert!(!check["hint"].as_str().unwrap().is_empty());
        }
    }
    assert_eq!(checks[8]["status"], "PASS");
    assert!(checks[8]["detail"]
        .as_str()
        .unwrap()
        .contains("generation=7"));
    assert_eq!(
        output.status.code(),
        Some(if checks.iter().any(|c| c["status"] == "FAIL") {
            5
        } else {
            0
        })
    );
}

#[tokio::test]
async fn doctor_text_prints_summary_and_rejects_unknown_options() {
    let runtime = TempDir::new().unwrap();
    let output = run_cli(runtime.path(), &["doctor"]).await;
    assert!(matches!(output.status.code(), Some(0 | 5)), "{output:?}");
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("helper_binary"));
    assert!(text.lines().last().unwrap().starts_with("doctor: "));

    for args in [
        vec!["doctor", "--unknown"],
        vec!["doctor", "--json", "extra"],
    ] {
        let output = run_cli(runtime.path(), &args).await;
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("routelanectl doctor [--json]"));
    }
}

#[tokio::test]
async fn migrated_profile_requires_routing_acknowledgement() {
    // The original invocation on a migrated (schema 2) document.
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, profile_json());
    let server = serve_sequence(runtime.path(), vec![preview_step("work", vec![])]).await;

    let output = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;

    assert_eq!(
        server.await.unwrap(),
        0,
        "no ApplyProfile after the preview"
    );
    assert_eq!(output.status.code(), Some(6));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("migrated"), "stderr: {stderr}");
    assert!(stderr.contains(ACK), "stderr: {stderr}");
    assert!(stderr.contains("nothing was applied"), "stderr: {stderr}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), profile_json());
}

#[tokio::test]
async fn local_network_warning_requires_acknowledgement() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    let document = v4_profile_json("PreserveSystem", LAB_RULE);
    write_private(&config, &document);
    let server = serve_sequence(
        runtime.path(),
        vec![preview_step("work", vec![lab_warning()])],
    )
    .await;

    let refused = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;

    assert_eq!(server.await.unwrap(), 0);
    assert_eq!(refused.status.code(), Some(6));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("lab-route"), "stderr: {stderr}");
    assert!(stderr.contains("10.65.201.0/24"), "stderr: {stderr}");
    assert!(refused.stderr.len() < 1024);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), document);

    std::fs::remove_dir_all(runtime.path().join("routelane")).unwrap();
    let server = serve_sequence(
        runtime.path(),
        vec![
            preview_step("work", vec![lab_warning()]),
            apply_step("work", 5),
        ],
    )
    .await;
    let acknowledged = run_cli(
        runtime.path(),
        &["apply-profile", config.to_str().unwrap(), ACK],
    )
    .await;
    assert_eq!(server.await.unwrap(), 0);
    assert!(acknowledged.status.success());
    assert_eq!(
        String::from_utf8(acknowledged.stdout).unwrap(),
        "applied generation=5\n"
    );
}

#[tokio::test]
async fn site_options_require_acknowledgement() {
    let site = r#"[{"id":"site","enabled":true,"priority":10,"source":"Any","target":{"Domain":"site.example"},"action":{"Route":"vpn"}}]"#;
    for (option, disclosure) in [
        ("\"automatic_addresses\":true", "automatic addresses"),
        ("\"rule_dns\":true", "vpn: site.example"),
        ("\"quota_stop\":[\"vpn\"]", "quota stop"),
    ] {
        let runtime = TempDir::new().unwrap();
        let config = runtime.path().join("profile.json");
        let document = v4_profile_json("PreserveSystem", site).replace(
            "\"automatic_failover\":true",
            &format!("\"automatic_failover\":true,{option}"),
        );
        write_private(&config, document);
        let server = serve_sequence(runtime.path(), vec![preview_step("work", vec![])]).await;

        let output = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;

        assert_eq!(server.await.unwrap(), 0);
        assert_eq!(output.status.code(), Some(6), "{option}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(disclosure), "stderr: {stderr}");
    }
}

#[tokio::test]
async fn use_primary_requires_acknowledgement() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, v4_profile_json("UsePrimary", "[]"));
    let server = serve_sequence(runtime.path(), vec![preview_step("work", vec![])]).await;

    let output = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;

    assert_eq!(server.await.unwrap(), 0);
    assert_eq!(output.status.code(), Some(6));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("UsePrimary"), "stderr: {stderr}");
}

#[tokio::test]
async fn ordinary_preserve_system_apply_needs_no_acknowledgement() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, v4_profile_json("PreserveSystem", "[]"));
    let server = serve_sequence(
        runtime.path(),
        vec![preview_step("work", vec![]), apply_step("work", 3)],
    )
    .await;

    let output = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;

    assert_eq!(server.await.unwrap(), 0);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "applied generation=3\n"
    );
}

#[tokio::test]
async fn unavailable_preview_refuses_even_when_acknowledged() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, v4_profile_json("PreserveSystem", LAB_RULE));
    let server = serve_sequence(
        runtime.path(),
        vec![(
            Box::new(|request| assert!(matches!(request, DaemonRequest::PreviewProfile(_)))),
            Err(IpcError::new(
                "DAEMON_PREVIEW_UNAVAILABLE",
                "connected networks were not observed",
            )),
        )],
    )
    .await;

    let output = run_cli(
        runtime.path(),
        &["apply-profile", config.to_str().unwrap(), ACK],
    )
    .await;

    assert_eq!(server.await.unwrap(), 0, "never applied without a preview");
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("DAEMON_PREVIEW_UNAVAILABLE"));
}

#[tokio::test]
async fn acknowledgement_flag_is_only_an_apply_option() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, v4_profile_json("PreserveSystem", "[]"));
    let path = config.to_str().unwrap();
    for args in [
        vec!["status", ACK],
        vec!["deactivate", ACK],
        vec!["apply-profile", path, ACK, ACK],
        vec!["apply-profile", path, "--profile"],
        vec!["apply-profile", path, "--unknown"],
    ] {
        let output = run_cli(runtime.path(), &args).await;
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
    }
}

#[tokio::test]
async fn apply_timeout_is_reported_and_never_replayed() {
    let runtime = TempDir::new().unwrap();
    let config = runtime.path().join("profile.json");
    write_private(&config, v4_profile_json("PreserveSystem", "[]"));
    let socket_dir = runtime.path().join("routelane");
    std::fs::create_dir(&socket_dir).unwrap();
    let listener = UnixListener::bind(socket_dir.join("routelane.sock")).unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request: DaemonEnvelope = read_frame(&mut stream).await.unwrap();
        assert!(matches!(request.request, DaemonRequest::PreviewProfile(_)));
        let preview = DaemonResult::Preview(RoutingPreview {
            policy_hash: plan_hash("3"),
            warnings: vec![],
        });
        write_frame(
            &mut stream,
            &DaemonResponse::success(request.request_id, preview),
        )
        .await
        .unwrap();
        let (mut apply, _) = listener.accept().await.unwrap();
        let request: DaemonEnvelope = read_frame(&mut apply).await.unwrap();
        assert!(matches!(
            request.request,
            DaemonRequest::ApplyPreviewed { .. }
        ));
        // Never answered; a resend would arrive as another connection.
        tokio::time::timeout(Duration::from_secs(7), listener.accept())
            .await
            .is_ok()
    });

    let output = run_cli(runtime.path(), &["apply-profile", config.to_str().unwrap()]).await;

    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("IPC_TIMEOUT"));
    assert!(!server.await.unwrap(), "the apply was not replayed");
}

#[tokio::test]
async fn explain_names_the_exit_rule_and_disagreeing_dns() {
    use routelane::backend::DestinationExit;
    use routelane::ipc::{DestinationAddress, DestinationReport, LaneAnswer};
    let runtime = TempDir::new().unwrap();
    let address = |text: &str| text.parse().unwrap();
    let report = DestinationReport {
        host: "example.org".into(),
        active: true,
        addresses: vec![
            DestinationAddress {
                address: address("192.0.2.1"),
                exit: DestinationExit::Lane {
                    lane_id: "vinn".into(),
                    interface: "wwan0".into(),
                },
                rule_id: Some("rule-1".into()),
                current: true,
            },
            DestinationAddress {
                address: address("198.51.100.9"),
                exit: DestinationExit::System,
                rule_id: None,
                current: false,
            },
        ],
        dns: [
            ("vinn", "wwan0", "192.0.2.1"),
            ("lan", "eth0", "198.51.100.9"),
        ]
        .map(|(lane, interface, answer)| LaneAnswer {
            lane_id: lane.into(),
            interface: interface.into(),
            addresses: vec![address(answer)],
        })
        .into(),
        stopped: ["vinn".into()].into(),
    };
    serve_once(
        runtime.path(),
        |request| {
            assert_eq!(
                *request,
                DaemonRequest::ExplainDestination {
                    host: "https://example.org/x".into()
                }
            )
        },
        Ok(DaemonResult::Destination(report)),
    )
    .await;
    let output = run_cli(runtime.path(), &["explain", "https://example.org/x"]).await;
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    for expected in [
        "192.0.2.1 exit=wwan0 (stopped) rule=rule-1\n",
        "198.51.100.9 exit=system rule=- (not in the current system answer)",
        "dns eth0: 198.51.100.9",
    ] {
        assert!(text.contains(expected), "{text}");
    }

    let usage = run_cli(runtime.path(), &["explain"]).await;
    assert_eq!(usage.status.code(), Some(2));
}
