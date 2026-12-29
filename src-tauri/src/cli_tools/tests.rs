use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

use super::antigravity::*;
use super::codex_dsh::*;
use super::node_npm::*;
use super::types::*;
    #[test]
    fn test_credential_presence_mapping_frees_without_inspecting_buffer() {
        assert_eq!(
            serde_json::to_string(&AntigravityStoredCredentialStatus::Present).unwrap(),
            "\"present\""
        );
        assert_eq!(
            serde_json::to_string(&AntigravityStoredCredentialStatus::NotFound).unwrap(),
            "\"not_found\""
        );
        assert_eq!(
            serde_json::to_string(&AntigravityStoredCredentialStatus::Unknown).unwrap(),
            "\"unknown\""
        );

        let mut freed = 0;
        let present = classify_credential_read_result(
            true,
            1usize as *mut std::ffi::c_void,
            0,
            1168,
            |_| freed += 1,
        );
        assert_eq!(present, AntigravityStoredCredentialStatus::Present);
        assert_eq!(freed, 1);

        let missing = classify_credential_read_result(
            false,
            std::ptr::null_mut(),
            1168,
            1168,
            |_| panic!("must not free a null credential pointer"),
        );
        assert_eq!(missing, AntigravityStoredCredentialStatus::NotFound);

        let unknown = classify_credential_read_result(
            false,
            std::ptr::null_mut(),
            5,
            1168,
            |_| panic!("must not free a null credential pointer"),
        );
        assert_eq!(unknown, AntigravityStoredCredentialStatus::Unknown);

        let mut freed_after_error = 0;
        let error_with_pointer = classify_credential_read_result(
            false,
            2usize as *mut std::ffi::c_void,
            5,
            1168,
            |pointer| {
                assert_eq!(pointer as usize, 2);
                freed_after_error += 1;
            },
        );
        assert_eq!(error_with_pointer, AntigravityStoredCredentialStatus::Unknown);
        assert_eq!(freed_after_error, 1);

        let success_with_null = classify_credential_read_result(
            true,
            std::ptr::null_mut(),
            0,
            1168,
            |_| panic!("must not free a null credential pointer"),
        );
        assert_eq!(success_with_null, AntigravityStoredCredentialStatus::Unknown);
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_credential_query_uses_exact_target_and_generic_type() {
        let mut freed = 0;
        let status = query_antigravity_stored_credential_presence_with(
            |target, credential_type, credential| {
                assert_eq!(
                    credential_type,
                    windows_sys::Win32::Security::Credentials::CRED_TYPE_GENERIC
                );
                let mut length = 0;
                unsafe {
                    while *target.add(length) != 0 {
                        length += 1;
                    }
                    let target = std::slice::from_raw_parts(target, length);
                    assert_eq!(String::from_utf16(target).unwrap(), "gemini:antigravity");
                    *credential = 1usize as *mut std::ffi::c_void;
                }
                (true, 0)
            },
            |pointer| {
                assert_eq!(pointer as usize, 1);
                freed += 1;
            },
        );

        assert_eq!(status, AntigravityStoredCredentialStatus::Present);
        assert_eq!(freed, 1);
    }

    #[test]
    fn test_cli_path_resolution_non_existent() {
        let res = resolve_cli_path("non_existent_random_tool_xyz_12345");
        assert!(res.is_none());
    }

    #[test]
    fn test_dsh_auth_snapshot_keeps_credentials_and_api_connectivity_distinct() {
        let snapshot = DshAuthStatusSnapshot {
            api_key_status: "configured".into(),
            account_status: "signed_out".into(),
            api_connection_status: "configured".into(),
            web_status: "running".into(),
            observed_at: chrono::Utc::now().to_rfc3339(),
            diagnostic: Some(DshLaunchDiagnostic {
                outcome: "running".into(),
                started_at: Some(chrono::Utc::now().to_rfc3339()),
                ended_at: None,
                executable: Some("C:\\Program Files\\nodejs\\node.exe".into()),
                args: vec!["dsh web".into()],
                cwd: Some("C:\\Temp".into()),
                pid: Some(123),
                exit_code: None,
                exit_signal: None,
                error: None,
                log_path: Some("C:\\AppData\\dsh-web-startup.log".into()),
                log_write_failed: false,
            }),
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
        };
        let normalized = normalize_dsh_status(Some(snapshot));
        assert_eq!(normalized.0, "configured");
        assert_eq!(normalized.1, "signed_out");
        assert_eq!(normalized.2, "not_tested");
        assert_eq!(normalized.3, "running");
        assert!(normalized.4.is_some());
        assert_eq!(normalized.5.as_ref().unwrap().pid, Some(123));
    }

    #[test]
    fn test_dsh_auth_snapshot_stale_or_invalid_values_fail_closed() {
        let diagnostic = DshLaunchDiagnostic {
            outcome: "exited_with_error".into(),
            started_at: Some("2026-01-01T00:00:00Z".into()),
            ended_at: Some("2026-01-01T00:00:01Z".into()),
            executable: None,
            args: Vec::new(),
            cwd: None,
            pid: Some(99),
            exit_code: Some(1),
            exit_signal: None,
            error: Some("startup failed".into()),
            log_path: Some("dsh-web-startup.log".into()),
            log_write_failed: false,
        };
        let stale = DshAuthStatusSnapshot {
            api_key_status: "configured".into(),
            account_status: "credential_stored".into(),
            api_connection_status: "connected".into(),
            web_status: "stopped".into(),
            observed_at: "2020-01-01T00:00:00Z".into(),
            diagnostic: Some(diagnostic),
            monitor_session_id: None,
            open_web_pending: None,
            open_web_result: None,
        };
        let normalized = normalize_dsh_status(Some(stale));
        assert_eq!(normalized.0, "unknown");
        assert_eq!(normalized.1, "unknown");
        assert_eq!(normalized.2, "not_tested");
        assert_eq!(normalized.3, "stopped");
        assert_eq!(normalized.5.as_ref().unwrap().exit_code, Some(1));
        assert!(normalize_dsh_status(None).5.is_none());
    }

    #[test]
    fn test_open_dsh_web_ui_accepts_fresh_running_and_returns_busy_without_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let status_path = temp.path().join("dsh_auth_status.json");
        let session_id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let status_json = serde_json::json!({
            "api_key_status": "configured",
            "account_status": "credential_stored",
            "api_connection_status": "not_tested",
            "web_status": "running",
            "observed_at": now,
            "monitor_session_id": session_id,
            "open_web_pending": null,
            "open_web_result": null,
        });
        std::fs::write(&status_path, serde_json::to_vec(&status_json).unwrap()).unwrap();

        let first = open_dsh_web_ui_at(&status_path).unwrap();
        assert_eq!(first.status, "accepted");
        assert_eq!(first.monitor_session_id.as_deref(), Some(session_id.as_str()));
        let req_id = first.request_id.clone().unwrap();
        assert!(is_valid_uuid_str(&req_id));

        let trigger_path = temp.path().join("dsh_auth_status.json.open-web");
        let trigger_text = std::fs::read_to_string(&trigger_path).unwrap();
        assert!(!trigger_text.contains("http://"));
        assert!(!trigger_text.contains("token="));

        // Second request while trigger is unprocessed must return busy and NOT overwrite existing trigger
        let second = open_dsh_web_ui_at(&status_path).unwrap();
        assert_eq!(second.status, "busy");
        assert!(second.request_id.is_none());
        let after_text = std::fs::read_to_string(&trigger_path).unwrap();
        assert_eq!(trigger_text, after_text);
    }

    #[test]
    fn test_open_dsh_web_ui_rejects_stale_or_non_running_or_pending_status() {
        let temp = tempfile::tempdir().unwrap();
        let status_path = temp.path().join("dsh_auth_status.json");
        let session_id = uuid::Uuid::new_v4().to_string();

        // Stale (>10s old)
        let stale_at = (chrono::Utc::now() - chrono::Duration::seconds(14)).to_rfc3339();
        std::fs::write(
            &status_path,
            serde_json::to_vec(&serde_json::json!({
                "api_key_status": "configured",
                "account_status": "credential_stored",
                "api_connection_status": "not_tested",
                "web_status": "running",
                "observed_at": stale_at,
                "monitor_session_id": session_id,
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(open_dsh_web_ui_at(&status_path).is_err());

        // Pending already set in status JSON -> busy
        let fresh_at = chrono::Utc::now().to_rfc3339();
        std::fs::write(
            &status_path,
            serde_json::to_vec(&serde_json::json!({
                "api_key_status": "configured",
                "account_status": "credential_stored",
                "api_connection_status": "not_tested",
                "web_status": "running",
                "observed_at": fresh_at,
                "monitor_session_id": session_id,
                "open_web_pending": {
                    "request_id": uuid::Uuid::new_v4().to_string(),
                    "monitor_session_id": session_id,
                    "accepted_at": fresh_at,
                },
            }))
            .unwrap(),
        )
        .unwrap();
        let res = open_dsh_web_ui_at(&status_path).unwrap();
        assert_eq!(res.status, "busy");
    }

    #[cfg(windows)]
    #[test]
    fn test_resolve_koffi_module_path_resolves_dev_and_staged_resource() {
        // Dev node_modules (asserted when koffi is installed in the host repo)
        let dev_koffi = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("node_modules")
            .join("koffi");
        if dev_koffi.is_dir() {
            let dev_path = resolve_koffi_module_path(None);
            assert!(dev_path.is_some(), "Expected Koffi to resolve from dev node_modules");
        }

        // Staged resource dir
        let stage = tempfile::tempdir().unwrap();
        let nm = stage.path().join("resources").join("dsh-monitor").join("node_modules");
        std::fs::create_dir_all(nm.join("koffi")).unwrap();
        std::fs::create_dir_all(nm.join("@koromix").join("koffi-win32-x64")).unwrap();
        std::fs::write(nm.join("koffi").join("package.json"), r#"{"name":"koffi"}"#).unwrap();
        std::fs::write(
            nm.join("@koromix").join("koffi-win32-x64").join("package.json"),
            r#"{"name":"@koromix/koffi-win32-x64"}"#,
        )
        .unwrap();
        let staged = resolve_koffi_module_path(Some(stage.path())).unwrap();
        assert_eq!(staged.canonicalize().unwrap(), nm.join("koffi").canonicalize().unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn test_open_web_mutex_busy_across_threads_and_releases_on_drop() {
        let session_id = uuid::Uuid::new_v4().to_string();
        let name = open_web_mutex_name(&session_id);
        let guard = match acquire_named_mutex_windows(&name) {
            MutexAcquireOutcome::Acquired(g) => g,
            _ => panic!("expected initial mutex acquisition"),
        };

        let name_clone = name.clone();
        let busy_result = std::thread::spawn(move || {
            matches!(acquire_named_mutex_windows(&name_clone), MutexAcquireOutcome::Busy)
        })
        .join()
        .unwrap();
        assert!(busy_result, "expected second thread to observe WAIT_TIMEOUT (Busy)");

        drop(guard);

        let reacquired = std::thread::spawn(move || {
            matches!(acquire_named_mutex_windows(&name), MutexAcquireOutcome::Acquired(_))
        })
        .join()
        .unwrap();
        assert!(reacquired, "expected mutex to be acquirable after RAII drop");
    }

    #[test]
    fn test_resolve_dsh_cli_entry_from_installed_npm_shim() {
        let temp = tempfile::tempdir().unwrap();
        let shim = temp.path().join("dsh.cmd");
        let package = temp.path().join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(package.join("lib")).unwrap();
        std::fs::write(package.join("package.json"), r#"{"bin":{"dsh":"lib/bin.js"}}"#).unwrap();
        let entry = package.join("lib").join("bin.js");
        std::fs::write(&entry, "// local test entry").unwrap();
        let resolved = resolve_dsh_cli_entry_from_shim(&shim).unwrap();
        assert!(resolved.is_absolute());
        #[cfg(windows)]
        assert!(!resolved.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(resolved.canonicalize().unwrap(), entry.canonicalize().unwrap());
    }

    #[test]
    fn test_resolve_dsh_cli_entry_rejects_package_escape() {
        let temp = tempfile::tempdir().unwrap();
        let shim = temp.path().join("dsh.cmd");
        let package = temp.path().join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.json"), r#"{"bin":{"dsh":"../outside.js"}}"#).unwrap();
        assert!(resolve_dsh_cli_entry_from_shim(&shim).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_canonical_prefix_to_node_path_validates_prefixes() {
        assert_eq!(
            canonical_prefix_to_node_path(Path::new(r"\\?\C:\Users\Sohei\bin.js")).unwrap(),
            PathBuf::from(r"C:\Users\Sohei\bin.js")
        );
        assert_eq!(
            canonical_prefix_to_node_path(Path::new(r"\\?\UNC\server\share\dsh\bin.js")).unwrap(),
            PathBuf::from(r"\\server\share\dsh\bin.js")
        );
        assert!(
            canonical_prefix_to_node_path(Path::new(
                r"\\?\Volume{00000000-0000-0000-0000-000000000000}\dsh\bin.js"
            ))
            .is_err()
        );
        assert!(canonical_prefix_to_node_path(Path::new(r"relative\bin.js")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_resolve_dsh_cli_entry_handles_extended_length_and_unicode_paths_for_node() {
        let temp = tempfile::Builder::new()
            .prefix("dsh スペース 日本語 ")
            .tempdir()
            .unwrap();
        let shim = temp.path().join("dsh.cmd");
        let package = temp.path().join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(package.join("lib")).unwrap();
        std::fs::write(package.join("package.json"), r#"{"bin":{"dsh":"lib/bin.js"}}"#).unwrap();
        let entry = package.join("lib").join("bin.js");
        std::fs::write(&entry, "console.log('ok');\n").unwrap();

        let verbatim_shim = shim.parent().unwrap().canonicalize().unwrap().join("dsh.cmd");
        assert!(verbatim_shim.to_string_lossy().starts_with(r"\\?\"));

        let resolved = resolve_dsh_cli_entry_from_shim(&verbatim_shim).unwrap();
        assert!(!resolved.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(resolved.canonicalize().unwrap(), entry.canonicalize().unwrap());

        if let Ok(node_path) = resolve_node_path() {
            let output = std::process::Command::new(&node_path)
                .arg("--check")
                .arg(&resolved)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "node --check failed for {}: {}",
                resolved.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn test_cli_tools_state_serialization() {
        let state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "Process timed out after 120s".to_string(),
                recorded_at: "2026-11-01T00:00:00Z".to_string(),
            }),
            dsh_api_key_env_var: Some("DEEPSEEK_API_KEY".to_string()),
        };

        let json = serde_json::to_string_pretty(&state).unwrap();
        let parsed: CliToolsState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, state);
    }

    #[test]
    fn test_parse_cli_version_tokens() {
        let sample1 = "codex-cli 0.163.0\n";
        let ver1 = sample1.split_whitespace().last().unwrap();
        assert_eq!(ver1, "0.163.0");

        let sample2 = "0.2.1-rc.2\n";
        let ver2 = sample2.split_whitespace().last().unwrap();
        assert_eq!(ver2, "0.2.1-rc.2");

        let sample3 = "gemini 0.1.0\n";
        let ver3 = sample3.split_whitespace().last().unwrap();
        assert_eq!(ver3, "0.1.0");
    }

    #[test]
    fn test_semver_comparison() {
        assert!(compare_semver_update("0.163.0", "0.164.0"));
        assert!(compare_semver_update("v0.1.0", "0.2.0"));
        assert!(!compare_semver_update("1.0.0", "1.0.0"));
        assert!(!compare_semver_update("2.0.0", "1.9.9"));
    }

    #[test]
    fn test_two_cli_tools_catalog() {
        let tools = [
            ("codex", "Codex CLI", "@openai/codex", false),
            ("dsh", "DeepSeek Harness", "@deepseek-ai/dsh", true),
        ];
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].0, "codex");
        assert_eq!(tools[1].0, "dsh");
        assert_eq!(tools[1].2, "@deepseek-ai/dsh");
    }

    pub static TEST_OVERRIDE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[tokio::test]
    async fn test_unsupported_cli_tool_fails_fast() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let res = run_cli_install("unsupported_tool").await;
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("Unsupported CLI tool"));
    }

    #[tokio::test]
    async fn test_check_cli_tools_latest_version_with_mock() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let mut mocks = HashMap::new();
        mocks.insert("codex".to_string(), "0.164.0".to_string());
        mocks.insert("dsh".to_string(), "0.3.0".to_string());

        set_test_runner_override(true, Some(mocks));

        let res = check_cli_tools_latest_version().await;
        set_test_runner_override(false, None);

        // If node/npm are present on test host, check succeeds
        if let Ok(tools) = res {
            assert_eq!(tools.len(), 2);
            assert!(tools.iter().all(|t| t.name != "gemini"));
            let codex = tools.iter().find(|t| t.name == "codex").unwrap();
            assert_eq!(codex.latest_version.as_deref(), Some("0.164.0"));
            assert!(codex.check_id.is_some());
        }
    }

    #[tokio::test]
    async fn test_cli_update_requires_check_and_valid_id() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        // Clear cache
        {
            let mut guard = LATEST_CACHE.lock().unwrap();
            *guard = None;
        }

        // Calling update without check must fail
        let res = run_cli_update("codex", "fake-check-id-123").await;
        assert!(res.is_err());
        let err = res.unwrap_err();
        assert!(
            err.contains("No update check has been performed")
                || err.contains("Invalid or superseded update check ID"),
            "unexpected error message: {err}"
        );

        // Inject cache with a specific check_id
        {
            let mut guard = LATEST_CACHE.lock().unwrap();
            let mut versions = HashMap::new();
            versions.insert("codex".to_string(), "99.0.0".to_string());
            *guard = Some(EphemeralLatestCache {
                check_id: "valid-check-id-456".to_string(),
                checked_at: Instant::now(),
                checked_at_rfc3339: chrono::Utc::now().to_rfc3339(),
                versions,
                errors: HashMap::new(),
                node_path: resolve_node_path()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string()),
                node_version: Some("v20.0.0".to_string()),
                npm_path: resolve_npm_path()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string()),
                npm_version: Some("10.0.0".to_string()),
                cli_paths: HashMap::new(),
            });
        }

        // Mismatched check ID must fail
        let mismatch_res = run_cli_update("codex", "wrong-check-id-789").await;
        assert!(mismatch_res.is_err());
        assert!(mismatch_res
            .unwrap_err()
            .contains("Invalid or superseded update check ID"));

        // Clean up
        {
            let mut guard = LATEST_CACHE.lock().unwrap();
            *guard = None;
        }
    }

    #[test]
    fn test_env_allowlist_contents() {
        let allowlist = get_cli_tools_env_allowlist();
        let allowed_keys = [
            "PATH",
            "SYSTEMROOT",
            "COMSPEC",
            "PATHEXT",
            "TMP",
            "TEMP",
            "USERPROFILE",
            "HOME",
        ];
        for (k, _) in &allowlist {
            let key_str = k.to_string_lossy();
            assert!(
                allowed_keys.contains(&key_str.as_ref()),
                "Key '{}' is not in approved allowlist",
                key_str
            );
        }
    }

    #[test]
    fn test_cli_auth_env_allowlist_preserves_codex_home_and_excludes_credentials() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        std::env::set_var("CODEX_HOME", "C:\\mock\\codex\\home");
        std::env::set_var("OPENAI_API_KEY", "sk-secret-12345");
        std::env::set_var("CODEX_API_KEY", "secret-token-67890");

        let allowlist = get_cli_auth_env_allowlist();
        let keys: Vec<String> = allowlist
            .iter()
            .map(|(k, _)| k.to_string_lossy().to_string())
            .collect();

        assert!(
            keys.contains(&"CODEX_HOME".to_string()),
            "CODEX_HOME should be preserved"
        );
        assert!(
            !keys.contains(&"OPENAI_API_KEY".to_string()),
            "OPENAI_API_KEY must never be in auth status allowlist"
        );
        assert!(
            !keys.contains(&"CODEX_API_KEY".to_string()),
            "CODEX_API_KEY must never be in auth status allowlist"
        );

        // Clean up
        std::env::remove_var("CODEX_HOME");
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("CODEX_API_KEY");
    }

    #[test]
    fn test_launch_cli_auth_rejects_arbitrary_commands() {
        assert!(launch_cli_auth("arbitrary_command").is_err());
        assert!(launch_cli_auth("calc.exe").is_err());
        assert!(launch_cli_auth("codex & calc.exe").is_err());
        assert!(launch_cli_auth("").is_err());
    }

    #[tokio::test]
    async fn test_cli_auth_status_returns_codex_and_dsh_only() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let auth_list = get_cli_auth_status().await.unwrap();
        assert_eq!(auth_list.len(), 2);
        assert!(auth_list.iter().all(|a| a.name != "gemini"));

        let codex_auth = auth_list.iter().find(|a| a.name == "codex").unwrap();
        let expected_can_launch_login = resolve_cli_path("codex").is_some();
        assert_eq!(codex_auth.can_launch_login, expected_can_launch_login);

        let dsh_auth = auth_list.iter().find(|a| a.name == "dsh").unwrap();
        assert_eq!(dsh_auth.status, "unknown");
        let expected_key_status = if super::host::resolve_api_key_env_var("DEEPSEEK_API_KEY").is_some() {
            "configured"
        } else {
            "not_configured"
        };
        assert_eq!(
            dsh_auth.dsh_api_key_status.as_deref(),
            Some(expected_key_status)
        );
        assert_eq!(dsh_auth.dsh_api_connection_status.as_deref(), Some("not_tested"));
    }

    #[tokio::test]
    async fn test_gemini_is_rejected_and_node_prereq_retains_gemini_field() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        assert!(run_cli_install("gemini").await.is_err());
        assert!(run_cli_update("gemini", "dummy").await.is_err());
        assert!(launch_cli_auth("gemini").is_err());

        let tools = get_cli_tools_status_uncached().await.unwrap();
        assert!(tools.iter().all(|t| t.name != "gemini"));

        let prereq = NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("22.0.0".to_string()),
            node_major_version: Some(22),
            node_path: None,
            npm_installed: true,
            npm_version: Some("10.0.0".to_string()),
            npm_path: None,
            npm_global_prefix: None,
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
        };
        let json = serde_json::to_value(&prereq).unwrap();
        assert_eq!(json.get("gemini_node_ready").and_then(|v| v.as_bool()), Some(true));
    }

    #[tokio::test]
    async fn test_dsh_api_connection_classifications_and_secret_redaction() {
        use std::io::{Read, Write};
        let secret = "sk-test-deepseek-secret-9988776655";

        // 1. Not configured -> no network call
        let unconf = test_dsh_api_connection_with_base_url("http://127.0.0.1:1", None).await;
        assert_eq!(unconf.status, "not_configured");
        assert!(!unconf.message.contains(secret));

        // Helper to spawn a single-response local HTTP server
        fn spawn_mock_http(status_line: &'static str, body: &'static str) -> String {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
            format!("http://{addr}")
        }

        // 2. 200 JSON -> available
        let url_ok = spawn_mock_http("200 OK", r#"{"object":"list","data":[]}"#);
        let res_ok = test_dsh_api_connection_with_base_url(&url_ok, Some(secret)).await;
        assert_eq!(res_ok.status, "available");
        assert_eq!(res_ok.http_status, Some(200));
        assert!(!res_ok.message.contains(secret));

        // 3. 401 -> auth_error
        let url_401 = spawn_mock_http("401 Unauthorized", r#"{"error":"invalid"}"#);
        let res_401 = test_dsh_api_connection_with_base_url(&url_401, Some(secret)).await;
        assert_eq!(res_401.status, "auth_error");
        assert_eq!(res_401.http_status, Some(401));
        assert!(!res_401.message.contains(secret));

        // 4. 402/403/429 -> permission_or_quota_error
        for code_line in ["402 Payment Required", "403 Forbidden", "429 Too Many Requests"] {
            let url_q = spawn_mock_http(code_line, r#"{"error":"limit"}"#);
            let res_q = test_dsh_api_connection_with_base_url(&url_q, Some(secret)).await;
            assert_eq!(res_q.status, "permission_or_quota_error");
            assert!(!res_q.message.contains(secret));
        }

        // 5. 500 -> connection_error
        let url_500 = spawn_mock_http("500 Internal Server Error", r#"{"error":"server"}"#);
        let res_500 = test_dsh_api_connection_with_base_url(&url_500, Some(secret)).await;
        assert_eq!(res_500.status, "connection_error");
        assert_eq!(res_500.http_status, Some(500));
        assert!(!res_500.message.contains(secret));

        // 6. Unreachable port -> connection_error without leaking secret
        let res_err = test_dsh_api_connection_with_base_url("http://127.0.0.1:1", Some(secret)).await;
        assert_eq!(res_err.status, "connection_error");
        assert!(!res_err.message.contains(secret));
    }

    #[test]
    fn test_parse_codex_login_status_variants() {
        // 1. Logged in via ChatGPT
        let (st, at, msg) = parse_codex_login_status("Logged in using ChatGPT\nuser@example.com", "", Some(0), false);
        assert_eq!(st, "authenticated");
        assert_eq!(at.as_deref(), Some("chatgpt"));
        assert!(msg.is_none());

        // 2. Logged in via API key
        let (st, at, msg) = parse_codex_login_status("Logged in using API Key", "", Some(0), false);
        assert_eq!(st, "authenticated");
        assert_eq!(at.as_deref(), Some("api_key"));
        assert!(msg.is_none());

        // 3. Exit 0 but ambiguous/unverified output
        let (st, at, msg) = parse_codex_login_status("Some random banner", "", Some(0), false);
        assert_eq!(st, "unknown");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("did not confirm authentication"));

        // 4. Explicit unauthenticated
        let (st, at, msg) = parse_codex_login_status("Not logged in. Use codex login.", "", Some(1), false);
        assert_eq!(st, "not_authenticated");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("Not logged in"));

        // 5. Exit 1 with error signal (must be unknown, NOT not_authenticated)
        let (st, at, msg) = parse_codex_login_status("", "error: could not connect to auth endpoint", Some(1), false);
        assert_eq!(st, "unknown");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("Status check exit code: Some(1)"));

        // 6. Exit 1 with arbitrary output (must be unknown, NOT not_authenticated)
        let (st, at, _msg) = parse_codex_login_status("random failure", "", Some(1), false);
        assert_eq!(st, "unknown");
        assert!(at.is_none());

        // 7. Timeout (must be unknown)
        let (st, at, msg) = parse_codex_login_status("", "", None, true);
        assert_eq!(st, "unknown");
        assert!(at.is_none());
        assert!(msg.unwrap().contains("timed out"));
    }

    #[test]
    fn test_parse_codex_app_server_response_handshake_and_errors() {
        // 1. Successful initialize followed by successful account/read with email
        let stdout = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
{"jsonrpc":"2.0","id":2,"result":{"requiresOpenaiAuth":true,"account":{"type":"chatgpt","email":"test@example.com"}}}
"#;
        let res = parse_codex_app_server_response(stdout, "", Some(0), false).unwrap();
        assert_eq!(res.0.as_deref(), Some("chatgpt"));
        assert_eq!(res.1.as_deref(), Some("test@example.com"));
        assert_eq!(res.2, Some(true));

        // 2. Successful account/read without email (e.g. anonymous or missing email field)
        let stdout_no_email = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
{"jsonrpc":"2.0","id":2,"result":{"requiresOpenaiAuth":false,"account":{"type":"api_key"}}}
"#;
        let res_no_email = parse_codex_app_server_response(stdout_no_email, "", Some(0), false).unwrap();
        assert_eq!(res_no_email.0.as_deref(), Some("api_key"));
        assert_eq!(res_no_email.1, None);
        assert_eq!(res_no_email.2, Some(false));

        // 3. Initialize error returned
        let stdout_init_err = r#"
{"jsonrpc":"2.0","id":1,"error":{"code":-32600,"message":"Invalid Request"}}
"#;
        let err_init = parse_codex_app_server_response(stdout_init_err, "", Some(0), false).unwrap_err();
        assert!(err_init.contains("initialize error code -32600"));

        // 4. Missing initialize (account/read received directly)
        let stdout_missing_init = r#"
{"jsonrpc":"2.0","id":2,"result":{"requiresOpenaiAuth":true,"account":{"type":"chatgpt","email":"test@example.com"}}}
"#;
        let err_no_init = parse_codex_app_server_response(stdout_missing_init, "", Some(0), false).unwrap_err();
        assert!(err_no_init.contains("before successful initialize") || err_no_init.contains("Missing or failed initialize"));

        // 5. Account/read RPC error
        let stdout_acc_err = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"message":"Account read failed"}}
"#;
        let err_acc = parse_codex_app_server_response(stdout_acc_err, "", Some(0), false).unwrap_err();
        assert!(err_acc.contains("account/read error code -32001"));

        // 6. Process timed out
        let err_timeout = parse_codex_app_server_response("", "", None, true).unwrap_err();
        assert!(err_timeout.contains("timed out"));

        // 7. Non-zero exit code
        let err_nonzero = parse_codex_app_server_response("", "crash", Some(1), false).unwrap_err();
        assert!(err_nonzero.contains("exited with non-zero"));
        assert!(err_nonzero.contains("0x00000001"));

        // 8. Missing account/read response
        let stdout_only_init = r#"
{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"codex","version":"0.163.0"}}}
"#;
        let err_missing_acc = parse_codex_app_server_response(stdout_only_init, "", Some(0), false).unwrap_err();
        assert!(err_missing_acc.contains("Missing account/read response"));
    }

    #[test]
    fn test_parse_codex_dll_init_failure() {
        let code = Some(-1073741502i32); // 0xC0000142
        let (status, auth_type, msg) = parse_codex_login_status("", "", code, false);
        assert_eq!(status, "unknown");
        assert_eq!(auth_type, None);
        let msg_str = msg.unwrap();
        assert!(msg_str.contains("0xC0000142"));
        assert!(msg_str.contains("STATUS_DLL_INIT_FAILED"));

        let err = parse_codex_app_server_response("", "", code, false).unwrap_err();
        assert!(err.contains("0xC0000142"));
        assert!(err.contains("STATUS_DLL_INIT_FAILED"));
    }

    #[tokio::test]
    async fn test_cli_tools_cache_bounded_freshness_and_invalidation() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        invalidate_all_cli_caches();

        // 1. Manually seed CLI tools cache
        let fake_tools = vec![CliToolInfo {
            name: "codex".to_string(),
            display_name: "Codex CLI".to_string(),
            installed: true,
            path: Some("C:\\fake\\codex.exe".to_string()),
            installed_version: Some("0.26.0".to_string()),
            latest_version: None,
            latest_checked_at: None,
            check_id: None,
            package_name: "@openai/codex".to_string(),
            is_preview: false,
            update_available: false,
            prerequisite_error: None,
            execution_error: None,
            latest_check_error: None,
            outcome_unknown: None,
            status: CliToolStatus::Installed,
        }];

        {
            let mut guard = CLI_TOOLS_CACHE.lock().unwrap();
            *guard = Some((Instant::now(), fake_tools.clone()));
        }

        // Fresh cache returns seeded data without probing
        let cached = get_cli_tools_status_cached(false).await.unwrap();
        assert_eq!(cached, fake_tools);

        // Invalidate cache
        invalidate_cli_tools_cache();
        {
            let guard = CLI_TOOLS_CACHE.lock().unwrap();
            assert!(guard.is_none());
        }

        // 2. Auth status cache seeding and invalidation
        let fake_auth = vec![CliAuthInfo {
            name: "codex".to_string(),
            status: "authenticated".to_string(),
            auth_type: Some("chatgpt".to_string()),
            message: None,
            can_launch_login: true,
            account_identity: Some("user@example.com".to_string()),
            codex_home: None,
            last_checked_at: Some("2026-11-02T00:00:00Z".to_string()),
            dsh_api_key_status: None,
            dsh_api_key_env_var: None,
            dsh_account_status: None,
            dsh_api_connection_status: None,
            dsh_web_status: None,
            dsh_diagnostic: None,
            dsh_monitor_session_id: None,
            dsh_open_web_pending: None,
            dsh_open_web_result: None,
        }];

        {
            let mut guard = AUTH_STATUS_CACHE.lock().unwrap();
            *guard = Some((Instant::now(), fake_auth.clone()));
        }

        let cached_auth = get_cli_auth_status_cached(false).await.unwrap();
        assert_eq!(cached_auth, fake_auth);

        invalidate_auth_caches();
        {
            let guard = AUTH_STATUS_CACHE.lock().unwrap();
            assert!(guard.is_none());
        }

        // 3. Node prerequisites cache seeding and invalidation
        let fake_prereqs = NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("20.18.0".to_string()),
            node_major_version: Some(20),
            node_path: Some("C:\\fake\\node.exe".to_string()),
            npm_installed: true,
            npm_version: Some("10.8.2".to_string()),
            npm_path: Some("C:\\fake\\npm.cmd".to_string()),
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
            npm_global_prefix: Some("C:\\fake\\npm_global".to_string()),
        };

        {
            let mut guard = NODE_PREREQS_CACHE.lock().unwrap();
            *guard = Some((Instant::now(), fake_prereqs.clone()));
        }

        let cached_prereqs = get_prerequisites_status_cached(false).await;
        assert_eq!(cached_prereqs, fake_prereqs);

        invalidate_prerequisites_cache();
        {
            let guard = NODE_PREREQS_CACHE.lock().unwrap();
            assert!(guard.is_none());
        }

        invalidate_all_cli_caches();
    }

    #[test]
    fn test_resolve_cli_path_with_prefix_custom_dir() {
        let temp = std::env::temp_dir().join(format!("pct-test-prefix-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&temp);

        #[cfg(windows)]
        let target_file = temp.join("mocktool.cmd");
        #[cfg(not(windows))]
        let target_file = temp.join("mocktool");

        let _ = std::fs::write(&target_file, "echo hello");

        let resolved = resolve_cli_path_with_prefix("mocktool", Some(&temp));
        assert!(resolved.is_some());
        assert_eq!(resolved.unwrap(), target_file);

        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn test_cli_tool_info_serde_defaults() {
        let json = r#"{
            "name": "testtool",
            "display_name": "Test Tool",
            "installed": true,
            "path": "/bin/testtool",
            "installed_version": "1.0.0",
            "latest_version": null,
            "latest_checked_at": null,
            "check_id": null,
            "package_name": "@test/testtool",
            "is_preview": false,
            "update_available": false,
            "prerequisite_error": null
        }"#;

        let parsed: CliToolInfo = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.name, "testtool");
        assert_eq!(parsed.execution_error, None);
        assert_eq!(parsed.latest_check_error, None);
        assert_eq!(parsed.outcome_unknown, None);
        assert_eq!(parsed.status, CliToolStatus::NotInstalled);
    }

    #[test]
    fn test_cli_tool_status_serde_representation() {
        assert_eq!(serde_json::to_string(&CliToolStatus::NotInstalled).unwrap(), "\"not_installed\"");
        assert_eq!(serde_json::to_string(&CliToolStatus::Installed).unwrap(), "\"installed\"");
        assert_eq!(serde_json::to_string(&CliToolStatus::ExecutionError).unwrap(), "\"execution_error\"");
        assert_eq!(serde_json::to_string(&CliToolStatus::Unknown).unwrap(), "\"unknown\"");

        assert_eq!(serde_json::from_str::<CliToolStatus>("\"not_installed\"").unwrap(), CliToolStatus::NotInstalled);
        assert_eq!(serde_json::from_str::<CliToolStatus>("\"installed\"").unwrap(), CliToolStatus::Installed);
        assert_eq!(serde_json::from_str::<CliToolStatus>("\"execution_error\"").unwrap(), CliToolStatus::ExecutionError);
        assert_eq!(serde_json::from_str::<CliToolStatus>("\"unknown\"").unwrap(), CliToolStatus::Unknown);
    }

    #[tokio::test]
    async fn test_recover_cli_tool_state_timestamp_validation() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let isolated_state_path = temp_dir.path().join("cli_tools_state.json");
        set_state_file_override(Some(isolated_state_path));

        let ready_prereqs = NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("v20.10.0".to_string()),
            node_major_version: Some(20),
            node_path: Some("C:\\fake\\node.exe".to_string()),
            npm_installed: true,
            npm_version: Some("10.2.0".to_string()),
            npm_path: Some("C:\\fake\\npm.cmd".to_string()),
            npm_global_prefix: Some("C:\\fake\\prefix".to_string()),
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
        };
        set_prereqs_override(Some(ready_prereqs.clone()));

        struct CleanupGuard;
        impl Drop for CleanupGuard {
            fn drop(&mut self) {
                set_state_file_override(None);
                set_prereqs_override(None);
            }
        }
        let _guard = CleanupGuard;

        // 1. Invalid timestamp must be rejected and OUTCOME_UNKNOWN retained
        let invalid_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: "not-an-rfc3339-timestamp".to_string(),
            }),
            dsh_api_key_env_var: None,
        };
        let _ = write_cli_tools_state(&invalid_state);

        let err = recover_cli_tool_state("codex").await.unwrap_err();
        assert!(err.contains("Cannot verify recorded timestamp"));
        let state_after = read_cli_tools_state();
        assert!(state_after.outcome_unknown.is_some());

        // 2. Fresh timestamp (< 5s) must be rejected for debounce
        let fresh_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: chrono::Utc::now().to_rfc3339(),
            }),
            dsh_api_key_env_var: None,
        };
        let _ = write_cli_tools_state(&fresh_state);

        let debounce_err = recover_cli_tool_state("codex").await.unwrap_err();
        assert!(debounce_err.contains("Process termination drain in progress"));
        let state_after_debounce = read_cli_tools_state();
        assert!(state_after_debounce.outcome_unknown.is_some());

        let past_time = (chrono::Utc::now() - chrono::Duration::seconds(10)).to_rfc3339();

        // 2b. Missing or broken Node.js/npm prerequisites (§8.2: 状態確認に失敗する場合はブロックを維持し、理由を表示)
        // When Node.js and npm are unavailable, tool state cannot be established; OUTCOME_UNKNOWN must be retained.
        set_prereqs_override(Some(NodePrerequisiteStatus {
            node_installed: false,
            node_version: None,
            node_major_version: None,
            node_path: None,
            npm_installed: false,
            npm_version: None,
            npm_path: None,
            npm_global_prefix: None,
            node_npm_ready: false,
            gemini_node_ready: false,
            message: Some("Node.js is not installed".to_string()),
        }));

        let unready_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time.clone(),
            }),
            dsh_api_key_env_var: None,
        };
        let _ = write_cli_tools_state(&unready_state);

        let prereq_err = recover_cli_tool_state("codex").await.unwrap_err();
        assert!(prereq_err.contains("Node.js and npm are required to verify tool state"));
        assert!(prereq_err.contains("OUTCOME_UNKNOWN retained"));
        let state_after_unready = read_cli_tools_state();
        assert!(
            state_after_unready.outcome_unknown.is_some(),
            "OUTCOME_UNKNOWN must be retained when environment check cannot establish status due to missing Node/npm"
        );

        // Restore ready prerequisites for verified absent, broken, and installed recovery cases
        set_prereqs_override(Some(ready_prereqs.clone()));

        // 3. Elapsed timestamp (> 5s) on absent tool in isolated empty prefix
        // §8.2: Prior process ended, tool is absent -> clear OUTCOME_UNKNOWN and allow retry (status = NotInstalled)
        let empty_prefix_dir = tempfile::tempdir().unwrap();
        set_prefix_override(Some(empty_prefix_dir.path().to_path_buf()));
        struct EmptyPrefixCleanup;
        impl Drop for EmptyPrefixCleanup {
            fn drop(&mut self) {
                set_prefix_override(None);
            }
        }
        let _empty_prefix_guard = EmptyPrefixCleanup;

        let past_time = (chrono::Utc::now() - chrono::Duration::seconds(10)).to_rfc3339();
        let past_missing_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "dsh".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time.clone(),
            }),
            dsh_api_key_env_var: None,
        };
        let _ = write_cli_tools_state(&past_missing_state);

        let recovered_missing = recover_cli_tool_state("dsh").await.expect("Recovery must clear unknown state on absent tool");
        assert_eq!(recovered_missing.status, CliToolStatus::NotInstalled);
        assert_eq!(recovered_missing.outcome_unknown, None);
        let state_after_missing = read_cli_tools_state();
        assert_eq!(
            state_after_missing.outcome_unknown, None,
            "OUTCOME_UNKNOWN must be cleared to allow retry when prior process ended and tool is absent"
        );
        drop(_empty_prefix_guard);

        // 4. Elapsed timestamp (> 5s) on broken/corrupted tool in prefix
        // §8.2: Prior process ended, tool is broken -> clear OUTCOME_UNKNOWN and allow retry (status = ExecutionError)
        let broken_prefix_dir = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        {
            let broken_batch = broken_prefix_dir.path().join("dsh.cmd");
            std::fs::write(&broken_batch, "@exit /b 1\r\n").unwrap();
        }
        #[cfg(not(windows))]
        {
            let broken_script = broken_prefix_dir.path().join("dsh");
            std::fs::write(&broken_script, "#!/bin/sh\nexit 1\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&broken_script).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&broken_script, perms).unwrap();
            }
        }
        set_prefix_override(Some(broken_prefix_dir.path().to_path_buf()));
        struct BrokenPrefixCleanup;
        impl Drop for BrokenPrefixCleanup {
            fn drop(&mut self) {
                set_prefix_override(None);
            }
        }
        let _broken_prefix_guard = BrokenPrefixCleanup;

        let past_broken_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "dsh".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time.clone(),
            }),
            dsh_api_key_env_var: None,
        };
        let _ = write_cli_tools_state(&past_broken_state);

        let recovered_broken = recover_cli_tool_state("dsh").await.expect("Recovery must clear unknown state on broken tool");
        assert_eq!(recovered_broken.status, CliToolStatus::ExecutionError);
        assert_eq!(recovered_broken.outcome_unknown, None);
        let state_after_recover = read_cli_tools_state();
        assert_eq!(
            state_after_recover.outcome_unknown, None,
            "OUTCOME_UNKNOWN must be cleared to allow retry when prior process ended and tool is broken"
        );
        drop(_broken_prefix_guard);

        // 5. Deterministic hermetic verified success using PREFIX_OVERRIDE
        let prefix_dir = tempfile::tempdir().unwrap();
        let prefix = prefix_dir.path();
        let codex_pkg = prefix.join("node_modules").join("@openai").join("codex");
        std::fs::create_dir_all(&codex_pkg).unwrap();

        #[cfg(windows)]
        {
            let batch = prefix.join("codex.cmd");
            std::fs::write(&batch, "@echo 0.166.0\r\n").unwrap();
        }
        #[cfg(not(windows))]
        {
            let script = prefix.join("codex");
            std::fs::write(&script, "#!/bin/sh\necho 0.166.0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&script).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&script, perms).unwrap();
            }
        }

        set_prefix_override(Some(prefix.to_path_buf()));
        struct PrefixCleanup;
        impl Drop for PrefixCleanup {
            fn drop(&mut self) {
                set_prefix_override(None);
            }
        }
        let _prefix_guard = PrefixCleanup;

        let past_codex_state = CliToolsState {
            outcome_unknown: Some(CliToolOutcomeUnknown {
                tool_name: "codex".to_string(),
                message: "timeout".to_string(),
                recorded_at: past_time,
            }),
            dsh_api_key_env_var: None,
        };
        write_cli_tools_state(&past_codex_state).unwrap();

        let tool = recover_cli_tool_state("codex").await.expect("Deterministic recovery must succeed");
        assert_eq!(tool.status, CliToolStatus::Installed);
        assert_eq!(tool.outcome_unknown, None);
        assert!(tool.installed_version.is_some());
        let state_after_codex = read_cli_tools_state();
        assert_eq!(state_after_codex.outcome_unknown, None);
    }

    #[test]
    fn test_check_npm_package_installed_matrix() {
        let temp_dir1 = tempfile::tempdir().unwrap();
        let prefix1 = temp_dir1.path();

        let temp_dir2 = tempfile::tempdir().unwrap();
        let prefix2 = temp_dir2.path();

        // 1. Missing package in empty prefixes
        assert!(!check_npm_package_installed(Some(prefix1), "codex"));
        assert!(!check_npm_package_installed(Some(prefix2), "codex"));

        // 2. Package present in prefix1 node_modules/@openai/codex
        let pkg_dir = prefix1.join("node_modules").join("@openai").join("codex");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        assert!(check_npm_package_installed(Some(prefix1), "codex"));
        assert!(!check_npm_package_installed(Some(prefix1), "dsh"));

        // 3. Prefix isolation: prefix2 must NOT see package installed in prefix1
        assert!(!check_npm_package_installed(Some(prefix2), "codex"));

        // 4. Package present in prefix2 lib/node_modules/@deepseek-ai/dsh
        let dsh_pkg_dir = prefix2.join("lib").join("node_modules").join("@deepseek-ai").join("dsh");
        std::fs::create_dir_all(&dsh_pkg_dir).unwrap();
        assert!(check_npm_package_installed(Some(prefix2), "dsh"));
        // Prefix isolation: prefix1 must NOT see package installed in prefix2
        assert!(!check_npm_package_installed(Some(prefix1), "dsh"));
    }

    #[test]
    fn test_npm_env_allowlist_includes_appdata_without_leaking_to_auth() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let prev_appdata = std::env::var_os("APPDATA");
        std::env::set_var("APPDATA", r"C:\Users\TestUser\AppData\Roaming");
        struct AppDataCleanup(Option<std::ffi::OsString>);
        impl Drop for AppDataCleanup {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var("APPDATA", v),
                    None => std::env::remove_var("APPDATA"),
                }
            }
        }
        let _cleanup = AppDataCleanup(prev_appdata);

        let npm_env = get_npm_env_allowlist();
        let auth_env = get_cli_auth_env_allowlist();
        let base_env = get_cli_tools_env_allowlist();

        assert!(!base_env.iter().any(|(k, _)| k.eq_ignore_ascii_case("APPDATA")));
        assert!(!auth_env.iter().any(|(k, _)| k.eq_ignore_ascii_case("APPDATA")));
        #[cfg(windows)]
        {
            let appdata_entry = npm_env.iter().find(|(k, _)| k.eq_ignore_ascii_case("APPDATA"));
            assert_eq!(
                appdata_entry.map(|(_, v)| v.to_string_lossy().to_string()),
                Some(r"C:\Users\TestUser\AppData\Roaming".to_string())
            );
        }
    }

    #[test]
    fn test_validate_npm_global_prefix_rejects_unexpanded_and_relative() {
        assert!(validate_npm_global_prefix("").is_err());
        assert!(validate_npm_global_prefix(r"${APPDATA}\npm").is_err());
        assert!(validate_npm_global_prefix(r"%APPDATA%\npm").is_err());
        assert!(validate_npm_global_prefix("relative/npm").is_err());

        let temp_dir = tempfile::tempdir().unwrap();
        let uncreated_custom = temp_dir.path().join("custom-uncreated-prefix");
        assert!(!uncreated_custom.exists());
        let validated = validate_npm_global_prefix(&uncreated_custom.to_string_lossy()).unwrap();
        assert_eq!(validated, uncreated_custom);
    }

    #[test]
    fn test_dsh_install_timeout_and_diagnostic_are_truthful_and_bounded() {
        assert_eq!(cli_operation_timeout("dsh"), Duration::from_secs(600));
        assert_eq!(cli_operation_timeout("codex"), Duration::from_secs(120));
        let with_logs = format_cli_timeout_message(
            "Installation",
            "dsh",
            cli_operation_timeout("dsh"),
            Some(Path::new(r"C:\Users\test\npm-cache\_logs")),
        );
        assert!(with_logs.contains("600 seconds"));
        assert!(with_logs.contains(r"C:\Users\test\npm-cache\_logs"));
        let without_logs = format_cli_timeout_message(
            "Update",
            "dsh",
            cli_operation_timeout("dsh"),
            None,
        );
        assert!(without_logs.contains("Outcome unknown"));
        assert!(without_logs.contains("location is unavailable"));
        assert!(!without_logs.contains("120 seconds"));
    }

    #[test]
    fn test_validate_npm_cache_dir_requires_expanded_absolute_path() {
        assert!(validate_npm_cache_dir("").is_err());
        assert!(validate_npm_cache_dir(r"%APPDATA%\npm-cache").is_err());
        assert!(validate_npm_cache_dir("relative/cache").is_err());
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            validate_npm_cache_dir(&temp.path().to_string_lossy()).unwrap(),
            temp.path()
        );
        assert_eq!(
            npm_cache_logs_dir_from_result(Ok(temp.path().to_path_buf())),
            Some(temp.path().join("_logs"))
        );
        assert_eq!(npm_cache_logs_dir_from_result(Err("query failed".into())), None);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn test_query_npm_global_prefix_receives_appdata_and_respects_uncreated_custom_prefix() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let expected_appdata = temp_dir.path().join("MockAppData");
        let custom_uncreated = temp_dir.path().join("CustomNpmPrefix");

        let prev_appdata = std::env::var_os("APPDATA");
        std::env::set_var("APPDATA", &expected_appdata);
        struct AppDataCleanup(Option<std::ffi::OsString>);
        impl Drop for AppDataCleanup {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var("APPDATA", v),
                    None => std::env::remove_var("APPDATA"),
                }
            }
        }
        let _cleanup = AppDataCleanup(prev_appdata);

        // 1. Standard npm.cmd echoes %APPDATA%\npm when prefix -g is queried
        let mock_npm_std = temp_dir.path().join("npm-std.cmd");
        std::fs::write(
            &mock_npm_std,
            "@echo off\r\nif \"%1\"==\"prefix\" echo %APPDATA%\\npm\r\n",
        )
        .unwrap();
        let resolved_std = query_npm_global_prefix_validated(&mock_npm_std)
            .await
            .expect("Windows npm child must receive APPDATA");
        assert_eq!(resolved_std, expected_appdata.join("npm"));

        // 2. Custom uncreated absolute prefix must NOT be discarded just because !is_dir()
        let mock_npm_custom = temp_dir.path().join("npm-custom.cmd");
        std::fs::write(
            &mock_npm_custom,
            format!(
                "@echo off\r\nif \"%1\"==\"prefix\" echo {}\r\n",
                custom_uncreated.display()
            ),
        )
        .unwrap();
        let resolved_custom = query_npm_global_prefix(&mock_npm_custom).await;
        assert_eq!(resolved_custom, Some(custom_uncreated));

        // 3. Unexpanded ${APPDATA} or failing prefix -g must be rejected
        let mock_npm_bad = temp_dir.path().join("npm-bad.cmd");
        std::fs::write(
            &mock_npm_bad,
            "@echo off\r\nif \"%1\"==\"prefix\" echo ${APPDATA}\\npm\r\n",
        )
        .unwrap();
        assert!(query_npm_global_prefix_validated(&mock_npm_bad).await.is_err());

        let mock_npm_fail = temp_dir.path().join("npm-fail.cmd");
        std::fs::write(&mock_npm_fail, "@echo off\r\nexit /b 1\r\n").unwrap();
        assert!(query_npm_global_prefix_validated(&mock_npm_fail).await.is_err());
    }

    #[tokio::test]
    async fn test_timeout_invalidates_cli_tools_cache_for_subsequent_status_fetch() {
        let _test_lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let state_file = temp_dir.path().join("cli_tools_state.json");
        let prefix_dir = temp_dir.path().join("prefix");
        std::fs::create_dir_all(&prefix_dir).unwrap();

        set_state_file_override(Some(state_file.clone()));
        set_prefix_override(Some(prefix_dir.clone()));
        set_prereqs_override(Some(NodePrerequisiteStatus {
            node_installed: true,
            node_version: Some("22.0.0".to_string()),
            node_major_version: Some(22),
            node_path: Some("node".to_string()),
            npm_installed: true,
            npm_version: Some("10.0.0".to_string()),
            npm_path: Some("npm".to_string()),
            npm_global_prefix: Some(prefix_dir.to_string_lossy().to_string()),
            node_npm_ready: true,
            gemini_node_ready: true,
            message: None,
        }));
        invalidate_all_cli_caches();

        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                set_state_file_override(None);
                set_prefix_override(None);
                set_prereqs_override(None);
                invalidate_all_cli_caches();
            }
        }
        let _cleanup = Cleanup;

        // Warm the 60s CLI_TOOLS_CACHE with a non-unknown status
        let initial = get_cli_tools_status().await.unwrap();
        let initial_dsh = initial.iter().find(|t| t.name == "dsh").unwrap();
        assert_eq!(initial_dsh.status, CliToolStatus::NotInstalled);
        assert_eq!(initial_dsh.outcome_unknown, None);

        // Simulate timeout recording OUTCOME_UNKNOWN while cache is still warm (<60s)
        let state = read_cli_tools_state();
        record_timeout_outcome_unknown(
            state,
            "dsh",
            "Update process timed out after 120 seconds",
        );

        // Normal cached fetch (used by UI fetchTools(true)) must NOT return stale cached status
        let refetched = get_cli_tools_status().await.unwrap();
        let refetched_dsh = refetched.iter().find(|t| t.name == "dsh").unwrap();
        assert_eq!(refetched_dsh.status, CliToolStatus::Unknown);
        assert!(refetched_dsh
            .outcome_unknown
            .as_deref()
            .is_some_and(|m| m.contains("timed out")));
    }

    #[test]
    fn test_antigravity_cli_preflight_dev_gate_and_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-binary").unwrap();

        let home = temp.path().join("home");
        let cli_dir = home.join(".gemini").join("antigravity-cli");
        std::fs::create_dir_all(&cli_dir).unwrap();
        let settings_file = cli_dir.join("settings.json");
        let initial_settings = r#"{"mcpServers":{"poverello":{"command":"anthro-bridge.exe"}}}"#;
        std::fs::write(&settings_file, initial_settings).unwrap();

        // Non-dev channel must block
        let stable_status = inspect_antigravity_cli_at(Some(&exe), Some(&home), false);
        assert!(!stable_status.is_dev_channel);
        assert_eq!(stable_status.readiness, "unavailable");
        assert_eq!(stable_status.auth_status, "unknown");
        assert!(!stable_status.can_launch_login);
        assert!(!stable_status.installed);

        // Dev channel inspects read-only, computes sha256, reports available when agy.exe is valid, and never modifies settings.json
        let dev_status = inspect_antigravity_cli_at(Some(&exe), Some(&home), true);
        assert!(dev_status.is_dev_channel);
        assert!(dev_status.installed);
        assert!(dev_status.sha256.is_some());
        assert_eq!(dev_status.readiness, "available");
        assert_eq!(dev_status.auth_status, "unknown");
        assert!(dev_status.can_launch_login);
        assert!(dev_status.reasons.is_empty());
        assert_eq!(std::fs::read_to_string(&settings_file).unwrap(), initial_settings);

        // Missing agy.exe fails closed to unavailable
        let missing_exe = temp.path().join("missing-agy.exe");
        let missing_status = inspect_antigravity_cli_at(Some(&missing_exe), Some(&home), true);
        assert!(!missing_status.installed);
        assert_eq!(missing_status.readiness, "unavailable");
        assert!(!missing_status.can_launch_login);
    }

    #[test]
    fn test_antigravity_path_resolver_prefers_default_then_uses_path_candidates() {
        let temp = tempfile::tempdir().unwrap();
        let default_dir = temp.path().join("default").join("agy").join("bin");
        let invalid_dir = temp.path().join("invalid-entry");
        let path_dir = temp.path().join("path-entry");
        let later_path_dir = temp.path().join("later-path-entry");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(invalid_dir.join(ANTIGRAVITY_CLI_EXE_NAME)).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();
        std::fs::create_dir_all(&later_path_dir).unwrap();
        let default_exe = default_dir.join(ANTIGRAVITY_CLI_EXE_NAME);
        let path_exe = path_dir.join(ANTIGRAVITY_CLI_EXE_NAME);
        let later_path_exe = later_path_dir.join(ANTIGRAVITY_CLI_EXE_NAME);
        std::fs::write(&default_exe, b"default binary").unwrap();
        std::fs::write(&path_exe, b"PATH binary").unwrap();
        std::fs::write(&later_path_exe, b"later PATH binary").unwrap();

        let path_value = std::env::join_paths([
            invalid_dir.as_path(),
            path_dir.as_path(),
            later_path_dir.as_path(),
        ])
        .unwrap();
        let resolved = resolve_antigravity_cli_exe_path_from(
            Some(default_exe.as_path()),
            Some(path_value.as_os_str()),
        );
        assert_eq!(resolved.as_deref(), Some(default_exe.as_path()));

        std::fs::remove_file(&default_exe).unwrap();
        let resolved = resolve_antigravity_cli_exe_path_from(
            Some(default_exe.as_path()),
            Some(path_value.as_os_str()),
        );
        assert_eq!(resolved.as_deref(), Some(path_exe.as_path()));

        let beyond_limit_dir = temp.path().join("beyond-limit");
        std::fs::create_dir_all(&beyond_limit_dir).unwrap();
        let beyond_limit_exe = beyond_limit_dir.join(ANTIGRAVITY_CLI_EXE_NAME);
        std::fs::write(&beyond_limit_exe, b"beyond limit binary").unwrap();
        let mut many_path_dirs = (0..ANTIGRAVITY_PATH_CANDIDATE_LIMIT)
            .map(|index| temp.path().join(format!("missing-{index}")))
            .collect::<Vec<_>>();
        many_path_dirs.push(beyond_limit_dir);
        let long_path_value = std::env::join_paths(&many_path_dirs).unwrap();
        let resolved = resolve_antigravity_cli_exe_path_from(
            None,
            Some(long_path_value.as_os_str()),
        );
        assert_eq!(resolved, None);
    }

    #[test]
    fn test_antigravity_cli_auth_launch_safety_and_temp_dir_lifecycle() {
        let temp = tempfile::tempdir().unwrap();
        let temp_root = temp.path().join("launch-temp");
        std::fs::create_dir_all(&temp_root).unwrap();

        // 1. Non-dev / stable channel rejects launch without creating temp dir or spawning
        let mock_file = temp.path().join("mock-agy.exe");
        std::fs::write(&mock_file, b"not-a-real-pe").unwrap();
        let stable_err = launch_antigravity_cli_auth_with_channel(
            Some(&mock_file),
            false,
            Some(&temp_root),
        )
        .unwrap_err();
        assert!(stable_err.contains("restricted to dev builds"));
        assert_eq!(std::fs::read_dir(&temp_root).unwrap().count(), 0);

        // 2. Missing executable rejected
        let missing = temp.path().join("does-not-exist.exe");
        let missing_err =
            prepare_antigravity_cli_auth_launch(Some(&missing), true, Some(&temp_root)).unwrap_err();
        assert!(missing_err.contains("not found"));

        // 3. Windows directory junction / reparse point rejected
        #[cfg(windows)]
        {
            let real_dir = temp.path().join("real-bin");
            std::fs::create_dir_all(&real_dir).unwrap();
            let junction_dir = temp.path().join("junction-bin");
            let status = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&junction_dir)
                .arg(&real_dir)
                .status()
                .unwrap();
            assert!(status.success());
            let junc_err =
                prepare_antigravity_cli_auth_launch(Some(&junction_dir), true, Some(&temp_root))
                    .unwrap_err();
            assert!(junc_err.contains("reparse point") || junc_err.contains("symbolic link"));
        }

        // 4. Valid plan uses validated fixed path, empty temp dir, and CREATE_NEW_CONSOLE (0x00000010)
        let plan = prepare_antigravity_cli_auth_launch(Some(&mock_file), true, Some(&temp_root)).unwrap();
        assert_eq!(plan.exe_path, mock_file);
        assert!(plan.working_dir.starts_with(&temp_root));
        assert!(plan.working_dir.is_dir());
        assert_eq!(std::fs::read_dir(&plan.working_dir).unwrap().count(), 0);
        assert_eq!(plan.creation_flags, 0x00000010);

        // 5. Spawn failure immediately cleans up working_dir
        let failed_dir = plan.working_dir.clone();
        let spawn_err = spawn_antigravity_cli_auth_with_plan(plan).unwrap_err();
        #[cfg(target_os = "macos")]
        assert!(
            spawn_err.contains("Failed to open Terminal.app")
                || spawn_err.contains("Failed to launch"),
            "unexpected macOS spawn error: {spawn_err}"
        );
        #[cfg(not(target_os = "macos"))]
        assert!(spawn_err.contains("Failed to launch"));
        assert!(!failed_dir.exists());

        // 6. Successful mock process spawn -> normal exit -> background monitor removes working_dir
        #[cfg(windows)]
        {
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let whoami_exe = PathBuf::from(&system_root).join("System32").join("whoami.exe");
            if whoami_exe.is_file() {
                let ok_plan =
                    prepare_antigravity_cli_auth_launch(Some(&whoami_exe), true, Some(&temp_root))
                        .unwrap();
                let ok_dir = ok_plan.working_dir.clone();
                assert!(ok_dir.exists());
                spawn_antigravity_cli_auth_with_plan(ok_plan).unwrap();

                let mut cleaned = false;
                for _ in 0..40 {
                    if !ok_dir.exists() {
                        cleaned = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                assert!(cleaned, "Expected background monitor thread to remove temp dir after mock process exit");
            }
        }
    }

    #[test]
    fn test_antigravity_models_parser_and_go_gate_contract() {
        let valid_stdout = "Fetching available models...\ngemini-4-neon-low\tGemini 4 Neon (Low)\nclaude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)\n";
        let unauth_stderr = "Error: Authentication required. Please log in.";

        // Go gate not verified -> both valid list and unauthenticated text must return "unknown"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), valid_stdout, "", false, false, Some(3)),
            "unknown"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(3), "", unauth_stderr, false, false, Some(3)),
            "unknown"
        );

        // Go gate verified: valid tab-separated list -> "authenticated"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), valid_stdout, "", false, true, Some(3)),
            "authenticated"
        );

        // Go gate verified: measured exit code + auth rejection -> "not_authenticated"; wrong exit code -> "unknown"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(3), "", unauth_stderr, false, true, Some(3)),
            "not_authenticated"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(1), "", unauth_stderr, false, true, Some(3)),
            "unknown"
        );

        // All 8 fault/fallback/offline markers must yield "unknown" even when paired with valid model rows OR auth prompt
        let fault_markers = [
            "fallback",
            "offline",
            "using default",
            "cached models",
            "failed to fetch",
            "connection refused",
            "timed out",
            "network error",
        ];
        for marker in fault_markers {
            let err_with_marker = format!("Warning: {marker}");
            assert_eq!(
                parse_antigravity_models_auth_output(Some(0), valid_stdout, &err_with_marker, false, true, Some(3)),
                "unknown",
                "Expected unknown for valid list + fault marker '{marker}'"
            );
            let combined_auth_and_fault = format!("{unauth_stderr} ({marker})");
            assert_eq!(
                parse_antigravity_models_auth_output(Some(3), "", &combined_auth_and_fault, false, true, Some(3)),
                "unknown",
                "Expected unknown for auth prompt + fault marker '{marker}'"
            );
        }

        // Timeout, empty output, non-tab format -> "unknown"
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), valid_stdout, "", true, true, Some(3)),
            "unknown"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), "", "", false, true, Some(3)),
            "unknown"
        );
        assert_eq!(
            parse_antigravity_models_auth_output(Some(0), "gemini-4-neon-low Gemini 4 Neon", "", false, true, Some(3)),
            "unknown"
        );
    }

    #[tokio::test]
    async fn test_antigravity_cli_status_go_gate_and_generation_race() {
        let state = AntigravityAuthState::new();

        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-binary").unwrap();
        let inspected = inspect_antigravity_cli_at(Some(&exe), None, true);
        let actual_sha = inspected.sha256.clone().unwrap();

        // P1-1: Go gate disabled -> refresh=true must NOT invoke probe (0 launches) and returns "unknown"
        let disabled_gate = default_antigravity_cli_models_go_gate();
        let mut launch_count = 0usize;
        let res_no_go = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &disabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 0);
        assert_eq!(res_no_go.auth_status, "unknown");
        assert!(res_no_go.auth_checked_at.is_none());

        // Go gate enabled with matching SHA-256
        let enabled_gate = AntigravityCliModelsGoGate {
            enabled: true,
            verified_exe_path: Some(exe.clone()),
            verified_sha256: Some(actual_sha),
            not_authenticated_exit_code: Some(3),
        };

        // refresh=false uncached -> 0 probes, returns "unknown"
        let res_uncached = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            false,
            &enabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 0);
        assert_eq!(res_uncached.auth_status, "unknown");

        // refresh=true with Go gate -> 1 probe, caches "authenticated"
        let res_probed = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 1);
        assert_eq!(res_probed.auth_status, "authenticated");
        assert!(res_probed.auth_checked_at.is_some());

        // refresh=false within TTL -> 0 probes, returns cached "authenticated"
        let res_cached = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            false,
            &enabled_gate,
            &state,
            |_, _, _| {
                launch_count += 1;
                async { "not_authenticated" }
            },
        )
        .await;
        assert_eq!(launch_count, 1);
        assert_eq!(res_cached.auth_status, "authenticated");

        // P1-2: In-flight probe race with state.invalidate() -> stale result discarded, cache stays empty
        let res_raced = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            |_, _, _| async {
                state.invalidate();
                "authenticated"
            },
        )
        .await;
        assert_eq!(res_raced.auth_status, "unknown");
        assert!(res_raced.auth_checked_at.is_none());

        let res_after_race = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            false,
            &enabled_gate,
            &state,
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert_eq!(res_after_race.auth_status, "unknown");
        assert!(res_after_race.auth_checked_at.is_none());

        // P2: Concurrent refresh=true callers coalesce onto a single probe execution
        let coalesced_launches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c1 = coalesced_launches.clone();
        let c2 = coalesced_launches.clone();
        let fut1 = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            move |_, _, _| {
                c1.fetch_add(1, Ordering::SeqCst);
                async {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    "authenticated"
                }
            },
        );
        let fut2 = get_antigravity_cli_status_internal(
            Some(&exe),
            None,
            true,
            true,
            &enabled_gate,
            &state,
            move |_, _, _| {
                c2.fetch_add(1, Ordering::SeqCst);
                async { "not_authenticated" }
            },
        );
        let (r1, r2) = tokio::join!(fut1, fut2);
        assert_eq!(coalesced_launches.load(Ordering::SeqCst), 1);
        assert_eq!(r1.auth_status, "authenticated");
        assert_eq!(r2.auth_status, "authenticated");
    }

    #[test]
    fn test_antigravity_cli_probe_process_non_dev_reparse_and_timeout() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock").unwrap();
        let gate = AntigravityCliModelsGoGate {
            enabled: true,
            verified_exe_path: Some(exe.clone()),
            verified_sha256: Some("0".repeat(64)),
            not_authenticated_exit_code: Some(3),
        };
        // Non-dev -> "unknown"
        assert_eq!(
            probe_antigravity_cli_auth_at(Some(&exe), false, &gate, Some(&"0".repeat(64)), Duration::from_secs(1)),
            "unknown"
        );
        // SHA mismatch -> "unknown"
        assert_eq!(
            probe_antigravity_cli_auth_at(Some(&exe), true, &gate, Some(&"1".repeat(64)), Duration::from_secs(1)),
            "unknown"
        );

        #[cfg(windows)]
        {
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let ping_exe = PathBuf::from(&system_root).join("System32").join("PING.EXE");
            if ping_exe.is_file() {
                let sha = inspect_antigravity_cli_at(Some(&ping_exe), None, true).sha256.unwrap();
                let ping_gate = AntigravityCliModelsGoGate {
                    enabled: true,
                    verified_exe_path: Some(ping_exe.clone()),
                    verified_sha256: Some(sha.clone()),
                    not_authenticated_exit_code: Some(3),
                };
                // PING.EXE with non-existent arg / short timeout -> "unknown" and no panic/hang
                assert_eq!(
                    probe_antigravity_cli_auth_at(Some(&ping_exe), true, &ping_gate, Some(&sha), Duration::from_millis(50)),
                    "unknown"
                );
            }
        }
    }

    #[test]
    fn test_parse_antigravity_cli_version_output_strict_semver() {
        assert_eq!(parse_antigravity_cli_version_output("1.5.22\n"), Some("1.5.22".to_string()));
        assert_eq!(parse_antigravity_cli_version_output("  v1.5.5  \r\n"), Some("1.5.5".to_string()));
        assert_eq!(parse_antigravity_cli_version_output("1.5.5-rc.1\n"), Some("1.5.5-rc.1".to_string()));
        // Build metadata is validated and stripped from display/comparison string.
        assert_eq!(parse_antigravity_cli_version_output("1.5.5+build.42\n"), Some("1.5.5".to_string()));
        assert_eq!(parse_antigravity_cli_version_output("1.5.5-rc.1+b1\n"), Some("1.5.5-rc.1".to_string()));

        // Reject leading zeros, invalid prerelease, empty output, and multi-line warning chatter.
        assert_eq!(parse_antigravity_cli_version_output("01.2.3\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.02.3\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.2.3-\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.2.3-01\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("   \n  "), None);
        assert_eq!(parse_antigravity_cli_version_output("Warning: check config\n1.5.22\n"), None);
        assert_eq!(parse_antigravity_cli_version_output("1.5.22\nextra line\n"), None);
    }

    #[tokio::test]
    async fn test_antigravity_cli_version_cache_invalidation_and_generation_guard() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"binary-v1").unwrap();
        let state = AntigravityAuthState::new();
        let go_gate = AntigravityCliModelsGoGate {
            enabled: false,
            verified_exe_path: None,
            verified_sha256: None,
            not_authenticated_exit_code: None,
        };

        let launches = std::sync::Arc::new(AtomicUsize::new(0));
        let l1 = launches.clone();
        let r1 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            move |_| {
                l1.fetch_add(1, Ordering::SeqCst);
                async { Some("1.5.22".to_string()) }
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r1.installed_version.as_deref(), Some("1.5.22"));
        assert_eq!(launches.load(Ordering::SeqCst), 1);
        assert!(r1.latest_check_supported);

        // Cache hit: 0 additional launches
        let l2 = launches.clone();
        let r2 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            move |_| {
                l2.fetch_add(1, Ordering::SeqCst);
                async { Some("9.9.9".to_string()) }
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r2.installed_version.as_deref(), Some("1.5.22"));
        assert_eq!(launches.load(Ordering::SeqCst), 1);

        // SHA-256 change invalidates cache automatically
        std::fs::write(&exe, b"binary-v2").unwrap();
        let l3 = launches.clone();
        let r3 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            move |_| {
                l3.fetch_add(1, Ordering::SeqCst);
                async { Some("1.5.23".to_string()) }
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r3.installed_version.as_deref(), Some("1.5.23"));
        assert_eq!(launches.load(Ordering::SeqCst), 2);

        // update_in_progress == true -> 0 launches, returns None / unknown
        state.update_in_progress.store(true, Ordering::SeqCst);
        let l4 = launches.clone();
        let r4 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            true,
            true,
            &go_gate,
            &state,
            move |_| {
                l4.fetch_add(1, Ordering::SeqCst);
                async { Some("1.5.24".to_string()) }
            },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert_eq!(r4.installed_version, None);
        assert_eq!(r4.auth_status, "unknown");
        assert_eq!(launches.load(Ordering::SeqCst), 2);
        state.update_in_progress.store(false, Ordering::SeqCst);

        // Mid-flight status_generation invalidation discards stale version without caching or stamping older result
        let before_gen = state.current_status_generation();
        let r5 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            true,
            false,
            &go_gate,
            &state,
            |_| async {
                state.invalidate();
                Some("0.0.1-stale".to_string())
            },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r5.installed_version, None);
        assert!(r5.status_generation > before_gen);
        // Ensure stale value was NOT cached
        let r6 = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &go_gate,
            &state,
            |_| async { Some("1.5.23".to_string()) },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert_eq!(r6.installed_version.as_deref(), Some("1.5.23"));
    }

    static READER_SLOT_TEST_MUTEX: StdMutex<()> = StdMutex::new(());

    #[cfg(windows)]
    #[test]
    fn test_antigravity_windows_job_object_timeout_overflow_and_thread_cleanup() {
        let _slot_test_guard = READER_SLOT_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let cmd_exe = PathBuf::from(&system_root).join("System32").join("cmd.exe");
        if !cmd_exe.is_file() {
            return;
        }
        let before_threads = ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst);

        // 1. Normal completion with exact single-line version output
        let ok = run_antigravity_cli_command_bounded(
            &cmd_exe,
            &["/C", "echo 1.5.22"],
            None,
            Duration::from_secs(5),
            ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
        );
        assert_eq!(ok.exit_code, Some(0));
        assert!(!ok.timed_out);
        assert!(!ok.overflowed);
        assert!(ok.termination_confirmed);
        assert!(ok.drain_completed);
        assert_eq!(parse_antigravity_cli_version_output(&ok.stdout), Some("1.5.22".to_string()));

        // 2. Output overflow (> 64 KiB) triggers immediate termination + confirmed Job cleanup
        let ov = run_antigravity_cli_command_bounded(
            &cmd_exe,
            &["/C", "for /L %i in (1,1,4000) do @echo 123456789012345678901234567890"],
            None,
            Duration::from_secs(10),
            1024,
        );
        assert!(ov.overflowed);
        assert!(ov.termination_confirmed);
        assert!(ov.drain_completed);

        // 3. Timeout with descendant process (ping) -> 5-step Job termination confirms ActiveProcesses == 0
        for _ in 0..2 {
            let to = run_antigravity_cli_command_bounded(
                &cmd_exe,
                &["/C", "ping -n 10 127.0.0.1 >nul"],
                None,
                Duration::from_millis(120),
                ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
            );
            assert!(to.timed_out);
            assert!(to.termination_confirmed);
            assert!(to.drain_completed);
        }

        // Verify no lingering reader threads accumulated
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(
            ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst),
            before_threads
        );
    }

    #[test]
    fn test_antigravity_cli_effective_home_status_checked_at_and_legacy_serde() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy").unwrap();
        let home = temp.path().join("home");

        let dev = inspect_antigravity_cli_at(Some(&exe), Some(&home), true);
        assert_eq!(
            dev.effective_home.as_deref(),
            Some(home.join(".gemini").join("antigravity-cli").to_string_lossy().as_ref())
        );
        assert!(dev.status_checked_at.is_some());
        assert!(chrono::DateTime::parse_from_rfc3339(dev.status_checked_at.as_deref().unwrap()).is_ok());

        let non_dev = inspect_antigravity_cli_at(Some(&exe), Some(&home), false);
        assert_eq!(non_dev.effective_home, None);
        assert_eq!(non_dev.status_checked_at, None);

        // Legacy JSON without effective_home / status_checked_at must deserialize cleanly
        let legacy_json = r#"{
            "is_dev_channel": true,
            "installed": true,
            "path": "C:\\agy.exe",
            "sha256": "abc",
            "readiness": "available",
            "auth_status": "unknown",
            "can_launch_login": true,
            "reasons": [],
            "profile_retention_notice": "legacy notice"
        }"#;
        let parsed: AntigravityCliPreflightStatus = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.effective_home, None);
        assert_eq!(parsed.status_checked_at, None);
        assert!(!parsed.auth_check_supported);
        assert_eq!(parsed.profile_retention_notice, "legacy notice");
    }

    #[test]
    fn test_antigravity_reader_slot_reservation_concurrency_and_partial_failure() {
        let _slot_test_guard = READER_SLOT_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        // Test partial failure: reserve 2, consume 1, drop both -> counter returns to baseline.
        let baseline = ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst);
        {
            let mut res = try_reserve_antigravity_reader_slots(2).expect("should reserve 2 slots");
            assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline + 2);
            let slot1 = res.take_one().expect("should take 1st slot");
            // Simulate 2nd thread spawn failing before take_one() or after take_one(): drop both
            drop(slot1);
            assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline + 1);
            drop(res);
        }
        assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline);

        // Concurrency test: 32 threads trying to reserve 2 slots each concurrently must never exceed MAX.
        let peak = std::sync::Arc::new(AtomicUsize::new(0));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(32));
        let mut handles = Vec::new();
        for _ in 0..32 {
            let p = peak.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                if let Some(_guard) = try_reserve_antigravity_reader_slots(2) {
                    let cur = ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst);
                    p.fetch_max(cur, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert!(peak.load(Ordering::SeqCst) <= MAX_ANTIGRAVITY_READER_THREADS);
        assert_eq!(ANTIGRAVITY_ACTIVE_READER_THREADS.load(Ordering::SeqCst), baseline);
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_windows_handle_allowlist_fail_closed_and_normal_launch() {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let cmd_exe = PathBuf::from(&system_root).join("System32").join("cmd.exe");
        if !cmd_exe.is_file() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let sentinel1 = temp.path().join("should_not_exist_set_handle.txt");
        let sentinel2 = temp.path().join("should_not_exist_attr_list.txt");

        // 1. SetHandleInformation failure injection -> child must NOT be launched
        let cmd1 = format!("echo ran > \"{}\"", sentinel1.to_string_lossy());
        let res1 = run_antigravity_cli_command_bounded_with_faults(
            &cmd_exe,
            &["/C", &cmd1],
            None,
            Duration::from_secs(5),
            ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
            false,
            true,
            false,
        );
        assert_eq!(res1.exit_code, None);
        assert!(!sentinel1.exists(), "child process must not start when SetHandleInformation fails");

        // 2. PROC_THREAD_ATTRIBUTE_HANDLE_LIST failure injection -> child must NOT be launched
        let cmd2 = format!("echo ran > \"{}\"", sentinel2.to_string_lossy());
        let res2 = run_antigravity_cli_command_bounded_with_faults(
            &cmd_exe,
            &["/C", &cmd2],
            None,
            Duration::from_secs(5),
            ANTIGRAVITY_VERSION_MAX_OUTPUT_BYTES,
            false,
            false,
            true,
        );
        assert_eq!(res2.exit_code, None);
        assert!(!sentinel2.exists(), "child process must not start when PROC_THREAD_ATTRIBUTE_HANDLE_LIST fails");
    }

    #[test]
    fn test_parse_antigravity_changelog_latest_version() {
        let sample = "1.5.22:\n· Added agy usage\n1.5.21:\n· Older entry\n";
        assert_eq!(
            parse_antigravity_changelog_latest_version(sample),
            Some("1.5.22".to_string())
        );
        // Strips leading v and build metadata while keeping prerelease
        assert_eq!(
            parse_antigravity_changelog_latest_version("\n  v1.5.23-rc.1+b1:  \n· Notes\n"),
            Some("1.5.23-rc.1".to_string())
        );
        // Rejects invalid semver, leading zeros, missing colon, or empty output
        assert_eq!(parse_antigravity_changelog_latest_version("01.2.3:\n"), None);
        assert_eq!(parse_antigravity_changelog_latest_version("1.5.22\nno colon\n"), None);
        assert_eq!(parse_antigravity_changelog_latest_version("   \n"), None);
    }

    #[tokio::test]
    async fn test_check_antigravity_cli_latest_version_matrix_and_safety_guards() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-v1").unwrap();
        let state = AntigravityAuthState::new();

        // 1. Stable channel -> 0 launches
        let gate = default_antigravity_cli_models_go_gate();
        let launches = std::sync::Arc::new(AtomicUsize::new(0));
        let l0 = launches.clone();
        let stable = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            false,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l0.fetch_add(1, Ordering::SeqCst);
                async { Ok("1.5.22".to_string()) }
            },
        )
        .await;
        assert!(!stable.is_dev_channel);
        assert_eq!(launches.load(Ordering::SeqCst), 0);

        // 2. latest == installed -> up to date (update_available == false)
        let r_eq = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(r_eq.latest_check_supported);
        assert_eq!(r_eq.installed_version.as_deref(), Some("1.5.22"));
        assert_eq!(r_eq.latest_version.as_deref(), Some("1.5.22"));
        assert!(!r_eq.update_available);
        assert!(r_eq.latest_checked_at.is_some());
        assert_eq!(r_eq.latest_check_error, None);

        // 3. latest > installed -> update_available == true
        let r_upd = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.23".to_string()) },
        )
        .await;
        assert!(r_upd.update_available);
        assert_eq!(r_upd.latest_version.as_deref(), Some("1.5.23"));

        // 4. installed_version == None -> update_available == false
        state.invalidate();
        let r_no_inst = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { None },
            |_| async { Ok("1.5.23".to_string()) },
        )
        .await;
        assert_eq!(r_no_inst.installed_version, None);
        assert!(!r_no_inst.update_available);

        // 5. Error / timeout / non-zero exit records latest_check_error
        let r_err = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Err("Timed out checking Antigravity CLI changelog.".to_string()) },
        )
        .await;
        assert_eq!(r_err.latest_version, None);
        assert!(!r_err.update_available);
        assert!(r_err.latest_check_error.as_deref().unwrap_or("").contains("Timed out"));

        // 6. exec_lock write lock held (try_read contention) -> 0 launches
        {
            let _write_guard = state.exec_lock.write().await;
            let l_w = launches.clone();
            let r_w = check_antigravity_cli_latest_version_internal(
                Some(&exe),
                None,
                true,
                &gate,
                &state,
                |_| async { Some("1.5.22".to_string()) },
                move |_| {
                    l_w.fetch_add(1, Ordering::SeqCst);
                    async { Ok("1.5.25".to_string()) }
                },
            )
            .await;
            assert_eq!(launches.load(Ordering::SeqCst), 0);
            assert!(r_w.latest_check_error.is_some());
        }

        // 7. update_in_progress == true -> 0 launches
        state.update_in_progress.store(true, Ordering::SeqCst);
        let l_u = launches.clone();
        let r_u = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l_u.fetch_add(1, Ordering::SeqCst);
                async { Ok("1.5.25".to_string()) }
            },
        )
        .await;
        state.update_in_progress.store(false, Ordering::SeqCst);
        assert_eq!(launches.load(Ordering::SeqCst), 0);
        assert!(r_u.latest_check_error.is_some());

        // 8. unconfirmed_processes() > 0 -> 0 launches
        let state_unconf = AntigravityAuthState::new();
        state_unconf.record_unconfirmed_process();
        let l_uc = launches.clone();
        let r_uc = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state_unconf,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l_uc.fetch_add(1, Ordering::SeqCst);
                async { Ok("1.5.25".to_string()) }
            },
        )
        .await;
        assert_eq!(launches.load(Ordering::SeqCst), 0);
        assert!(r_uc.latest_check_error.is_some());

        // 9. Mid-flight status_generation invalidation discards stale result without caching
        let before_gen = state.current_status_generation();
        let r_stale = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async {
                state.invalidate();
                Ok("9.9.9".to_string())
            },
        )
        .await;
        assert_eq!(r_stale.latest_version, None);
        assert!(!r_stale.update_available);
        assert!(r_stale.status_generation > before_gen);
        assert!(state.latest_cache.lock().unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn test_antigravity_windows_drain_tail_large_output_and_slot_saturation() {
        let _slot_test_guard = READER_SLOT_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let cmd_exe = PathBuf::from(&system_root).join("System32").join("cmd.exe");
        if !cmd_exe.is_file() {
            return;
        }

        // > 2 KiB output with max_output_bytes=1024 and discard_after_limit=true completes cleanly without overflow
        let res = run_antigravity_cli_command_bounded_drain_tail(
            &cmd_exe,
            &[
                "/C",
                "echo 1.5.22:& for /L %i in (1,1,150) do @echo 123456789012345678901234567890",
            ],
            None,
            Duration::from_secs(10),
            1024,
        );
        assert_eq!(res.exit_code, Some(0));
        assert!(!res.overflowed);
        assert!(!res.timed_out);
        assert!(res.termination_confirmed);
        assert!(res.drain_completed);
        assert!(res.stdout.len() <= 1024);
        assert_eq!(
            parse_antigravity_changelog_latest_version(&res.stdout),
            Some("1.5.22".to_string())
        );

        // Non-zero exit code -> Err from probe_antigravity_cli_latest_version_at
        let state = AntigravityAuthState::new();
        let non_zero = run_antigravity_cli_command_bounded_drain_tail(
            &cmd_exe,
            &["/C", "exit /B 2"],
            None,
            Duration::from_secs(5),
            1024,
        );
        assert_eq!(non_zero.exit_code, Some(2));

        // Reader slot saturation -> 0 launches (exit_code == None)
        let _sat = try_reserve_antigravity_reader_slots(MAX_ANTIGRAVITY_READER_THREADS).unwrap();
        let blocked = run_antigravity_cli_command_bounded_drain_tail(
            &cmd_exe,
            &["/C", "echo 1.5.22:"],
            None,
            Duration::from_secs(5),
            1024,
        );
        assert_eq!(blocked.exit_code, None);
        drop(_sat);
        assert_eq!(state.unconfirmed_processes(), 0);
    }

    #[tokio::test]
    async fn test_check_antigravity_cli_latest_version_coalesces_concurrent_requests() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-v1").unwrap();
        let state = AntigravityAuthState::new();
        let launches = std::sync::Arc::new(AtomicUsize::new(0));
        let l1 = launches.clone();
        let l2 = launches.clone();

        let gate = default_antigravity_cli_models_go_gate();
        let fut1 = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l1.fetch_add(1, Ordering::SeqCst);
                async {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Ok("1.5.23".to_string())
                }
            },
        );
        let fut2 = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            move |_| {
                l2.fetch_add(1, Ordering::SeqCst);
                async { Ok("9.9.9".to_string()) }
            },
        );
        let (r1, r2) = tokio::join!(fut1, fut2);
        assert_eq!(launches.load(Ordering::SeqCst), 1);
        assert_eq!(r1.latest_version.as_deref(), Some("1.5.23"));
        assert_eq!(r2.latest_version.as_deref(), Some("1.5.23"));
        assert!(r1.update_available);
        assert!(r2.update_available);
    }

    #[tokio::test]
    async fn test_antigravity_auth_check_supported_across_all_three_paths() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("agy.exe");
        std::fs::write(&exe, b"mock-agy-v1").unwrap();
        let missing_exe = temp.path().join("missing-agy.exe");
        let sha = inspect_antigravity_cli_at(Some(&exe), None, true).sha256.unwrap();

        let verified_gate = AntigravityCliModelsGoGate {
            enabled: true,
            verified_exe_path: Some(exe.clone()),
            verified_sha256: Some(sha),
            not_authenticated_exit_code: Some(1),
        };
        let unverified_gate = default_antigravity_cli_models_go_gate();
        assert!(!unverified_gate.enabled);

        // Path 1: inspect_antigravity_cli_at / inspect_antigravity_cli_with_go_gate
        assert!(!inspect_antigravity_cli_at(Some(&exe), None, true).auth_check_supported);
        assert!(inspect_antigravity_cli_with_go_gate(Some(&exe), None, true, &verified_gate)
            .auth_check_supported);
        assert!(!inspect_antigravity_cli_with_go_gate(Some(&exe), None, false, &verified_gate)
            .auth_check_supported);
        assert!(!inspect_antigravity_cli_with_go_gate(
            Some(&missing_exe),
            None,
            true,
            &verified_gate
        )
        .auth_check_supported);

        // Path 2: get_antigravity_cli_status_with_runners (verified vs unverified, missing, non-dev)
        let state = AntigravityAuthState::new();
        let s_ver = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert!(s_ver.auth_check_supported);

        let s_unver = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            true,
            false,
            false,
            &unverified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert!(!s_unver.auth_check_supported);

        let s_non_dev = get_antigravity_cli_status_with_runners(
            Some(&exe),
            None,
            false,
            false,
            false,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_, _, _| async { "authenticated" },
        )
        .await;
        assert!(!s_non_dev.auth_check_supported);

        let s_missing = get_antigravity_cli_status_with_runners(
            Some(&missing_exe),
            None,
            true,
            false,
            false,
            &verified_gate,
            &state,
            |_| async { None },
            |_, _, _| async { "unknown" },
        )
        .await;
        assert!(!s_missing.auth_check_supported);

        // Path 3: check_antigravity_cli_latest_version_internal (verified vs unverified, missing, non-dev)
        let l_ver = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(l_ver.auth_check_supported);

        let l_unver = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            true,
            &unverified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(!l_unver.auth_check_supported);

        let l_non_dev = check_antigravity_cli_latest_version_internal(
            Some(&exe),
            None,
            false,
            &verified_gate,
            &state,
            |_| async { Some("1.5.22".to_string()) },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(!l_non_dev.auth_check_supported);

        let l_missing = check_antigravity_cli_latest_version_internal(
            Some(&missing_exe),
            None,
            true,
            &verified_gate,
            &state,
            |_| async { None },
            |_| async { Ok("1.5.22".to_string()) },
        )
        .await;
        assert!(!l_missing.auth_check_supported);
    }

    #[tokio::test]
    async fn test_update_antigravity_cli_safety_and_lifecycle() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let temp_dir = std::env::temp_dir().join(format!(
            "agy-update-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let fake_exe = temp_dir.join("agy.exe");
        std::fs::write(&fake_exe, b"fake").unwrap();

        let make_status = |installed_ver: &str, latest_ver: Option<&str>, update_avail: bool| {
            AntigravityCliPreflightStatus {
                is_dev_channel: true,
                installed: true,
                install_supported: false,
                path: Some(fake_exe.display().to_string()),
                path_source: Some("path".to_string()),
                sha256: Some("abc".to_string()),
                installed_version: Some(installed_ver.to_string()),
                readiness: "available".to_string(),
                auth_status: "authenticated".to_string(),
                auth_check_supported: true,
                auth_checked_at: None,
                auth_generation: 2,
                status_generation: 2,
                latest_check_supported: true,
                latest_version: latest_ver.map(|s| s.to_string()),
                update_available: update_avail,
                latest_checked_at: None,
                latest_check_error: None,
                outcome_unknown: None,
                effective_home: None,
                status_checked_at: None,
                can_launch_login: true,
                reasons: vec![],
                profile_retention_notice: String::new(),
            }
        };

        // 1. Happy path: valid TTL & generation -> runs update once, invalidates, unlocks, rechecks
        let state = AntigravityAuthState::new();
        {
            let mut g = state.latest_cache.lock().unwrap();
            *g = Some((
                Instant::now(),
                "1.5.25".to_string(),
                "2026-12-07T00:00:00Z".to_string(),
                state.current_status_generation(),
            ));
        }
        let update_calls = AtomicUsize::new(0);
        let recheck_calls = AtomicUsize::new(0);
        let ok_res = update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                update_calls.fetch_add(1, Ordering::SeqCst);
                AntigravityProcessOutcome {
                    exit_code: Some(0),
                    stdout: "updated".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async {
                recheck_calls.fetch_add(1, Ordering::SeqCst);
                assert!(!state.update_in_progress.load(Ordering::SeqCst));
                assert!(state.exec_lock.try_write().is_ok());
                make_status("1.5.25", Some("1.5.25"), false)
            },
        )
        .await
        .expect("happy path update should succeed");
        assert_eq!(update_calls.load(Ordering::SeqCst), 1);
        assert_eq!(recheck_calls.load(Ordering::SeqCst), 1);
        assert_eq!(ok_res.installed_version.as_deref(), Some("1.5.25"));
        assert!(!ok_res.update_available);
        assert!(state.latest_cache.lock().unwrap().is_none());

        // 2. Exclusive locks: update_in_progress == true or exec_lock held -> 0 launches
        state.update_in_progress.store(true, Ordering::SeqCst);
        let busy_flag = update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await;
        assert!(busy_flag.is_err());
        state.update_in_progress.store(false, Ordering::SeqCst);

        let _read_guard = state.exec_lock.read().await;
        let busy_lock = update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await;
        assert!(busy_lock.is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        drop(_read_guard);

        // 3. Unconfirmed processes > 0 -> 0 launches
        let unconfirmed_state = AntigravityAuthState::new();
        unconfirmed_state.record_unconfirmed_process();
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &unconfirmed_state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        // 4. Fixed-path validation rejection (non-regular file / directory, plus symlink on unix or dir on all)
        assert!(update_antigravity_cli_internal(
            Some(&temp_dir),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        // 5. Pre-flight cache rejections: missing, expired TTL, mismatched generation, already up-to-date
        *state.latest_cache.lock().unwrap() = None;
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        *state.latest_cache.lock().unwrap() = Some((
            Instant::now() - CLI_TOOLS_CACHE_TTL - Duration::from_secs(1),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            state.current_status_generation(),
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        *state.latest_cache.lock().unwrap() = Some((
            Instant::now(),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            state.current_status_generation() + 99,
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { unreachable!() },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        *state.latest_cache.lock().unwrap() = Some((
            Instant::now(),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            state.current_status_generation(),
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.25".to_string()) },
            |_| async { unreachable!() },
            || async { unreachable!() },
        )
        .await
        .is_err());

        // 6. !termination_confirmed -> increments unconfirmed_processes, no recheck, releases locks
        let term_state = AntigravityAuthState::new();
        *term_state.latest_cache.lock().unwrap() = Some((
            Instant::now(),
            "1.5.25".to_string(),
            "2026-12-07T00:00:00Z".to_string(),
            term_state.current_status_generation(),
        ));
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &term_state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                    overflowed: false,
                    termination_confirmed: false,
                    drain_completed: false,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert_eq!(term_state.unconfirmed_processes(), 1);
        assert!(!term_state.update_in_progress.load(Ordering::SeqCst));
        assert!(term_state.exec_lock.try_write().is_ok());

        // 7. !drain_completed -> error, no recheck, releases locks
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: false,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        // 8. Non-zero exit code & timeout -> error, no recheck, releases locks
        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: Some(1),
                    stdout: String::new(),
                    stderr: "update failed".to_string(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        assert!(update_antigravity_cli_internal(
            Some(&fake_exe),
            &state,
            |_| async { Some("1.5.24".to_string()) },
            |_| async {
                AntigravityProcessOutcome {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async { unreachable!() },
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        assert!(state.exec_lock.try_write().is_ok());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn test_antigravity_cli_install_is_bounded_serialized_and_rechecks_fixed_path() {
        let temp_dir = tempfile::tempdir().unwrap();
        let missing_exe = temp_dir.path().join("agy.exe");
        assert_eq!(
            inspect_antigravity_cli_at(Some(&missing_exe), None, true).install_supported,
            cfg!(windows)
        );
        let make_status = |installed: bool| AntigravityCliPreflightStatus {
            is_dev_channel: true,
            installed,
            install_supported: cfg!(windows) && !installed,
            path: installed.then(|| missing_exe.display().to_string()),
            path_source: None,
            sha256: None,
            installed_version: None,
            readiness: if installed {
                "available"
            } else {
                "unavailable"
            }
            .to_string(),
            auth_status: "unknown".to_string(),
            auth_check_supported: false,
            auth_checked_at: None,
            auth_generation: 1,
            status_generation: 1,
            latest_check_supported: false,
            latest_version: None,
            update_available: false,
            latest_checked_at: None,
            latest_check_error: None,
            outcome_unknown: None,
            effective_home: None,
            status_checked_at: None,
            can_launch_login: false,
            reasons: Vec::new(),
            profile_retention_notice: String::new(),
        };

        let state = AntigravityAuthState::new();
        let install_calls = AtomicUsize::new(0);
        let recheck_calls = AtomicUsize::new(0);
        let installed = install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async {
                install_calls.fetch_add(1, Ordering::SeqCst);
                std::fs::write(&missing_exe, b"installed test executable").unwrap();
                AntigravityProcessOutcome {
                    exit_code: Some(0),
                    stdout: "secret installer output".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async {
                let attempt = recheck_calls.fetch_add(1, Ordering::SeqCst);
                assert!(!state.update_in_progress.load(Ordering::SeqCst));
                assert!(state.exec_lock.try_write().is_ok());
                make_status(attempt >= 1)
            },
            Duration::ZERO,
        )
        .await
        .expect("installed executable should be confirmed");
        assert!(installed.installed);
        assert_eq!(install_calls.load(Ordering::SeqCst), 1);
        assert_eq!(recheck_calls.load(Ordering::SeqCst), 2);

        let state = AntigravityAuthState::new();
        assert!(install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async { unreachable!("existing install target must not launch") },
            || async { unreachable!("existing install target must not recheck") },
            Duration::ZERO,
        )
        .await
        .unwrap_err()
        .contains("already present"));
        std::fs::remove_file(&missing_exe).unwrap();

        let non_file_target = temp_dir.path().join("agy-target-directory");
        std::fs::create_dir(&non_file_target).unwrap();
        assert!(!inspect_antigravity_cli_at(Some(&non_file_target), None, true).install_supported);
        let state = AntigravityAuthState::new();
        assert!(install_antigravity_cli_internal(
            Some(&non_file_target),
            true,
            true,
            &state,
            || async { unreachable!("non-file target must not launch") },
            || async { unreachable!("non-file target must not recheck") },
            Duration::ZERO,
        )
        .await
        .unwrap_err()
        .contains("not a regular file"));

        let state = AntigravityAuthState::new();
        state.update_in_progress.store(true, Ordering::SeqCst);
        assert!(install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async { unreachable!("busy install must not launch") },
            || async { unreachable!("busy install must not recheck") },
            Duration::ZERO,
        )
        .await
        .is_err());
        state.update_in_progress.store(false, Ordering::SeqCst);

        let state = AntigravityAuthState::new();
        let read_guard = state.exec_lock.read().await;
        assert!(install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async { unreachable!("busy CLI lock must not launch") },
            || async { unreachable!("busy CLI lock must not recheck") },
            Duration::ZERO,
        )
        .await
        .is_err());
        assert!(!state.update_in_progress.load(Ordering::SeqCst));
        drop(read_guard);

        let state = AntigravityAuthState::new();
        let err = install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async {
                AntigravityProcessOutcome {
                    exit_code: Some(1),
                    stdout: "secret installer output".to_string(),
                    stderr: "secret error output".to_string(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async { panic!("failed installation must not be rechecked") },
            Duration::ZERO,
        )
        .await
        .unwrap_err();
        assert!(!err.contains("secret"));
        assert!(!state.update_in_progress.load(Ordering::SeqCst));

        let state = AntigravityAuthState::new();
        let err = install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async {
                AntigravityProcessOutcome {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async { panic!("timed out installation must not be rechecked") },
            Duration::ZERO,
        )
        .await
        .unwrap_err();
        assert!(err.contains("unknown"));
        assert!(!state.update_in_progress.load(Ordering::SeqCst));

        let state = AntigravityAuthState::new();
        let recheck_calls = AtomicUsize::new(0);
        let err = install_antigravity_cli_internal(
            Some(&missing_exe),
            true,
            true,
            &state,
            || async {
                AntigravityProcessOutcome {
                    exit_code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                    overflowed: false,
                    termination_confirmed: true,
                    drain_completed: true,
                }
            },
            || async {
                recheck_calls.fetch_add(1, Ordering::SeqCst);
                make_status(false)
            },
            Duration::ZERO,
        )
        .await
        .unwrap_err();
        assert!(err.contains("not found at the fixed installation path"));
        assert_eq!(
            recheck_calls.load(Ordering::SeqCst),
            ANTIGRAVITY_CLI_INSTALL_RECHECK_ATTEMPTS
        );
    }
    #[test]
    fn test_apply_windows_stored_credential_auth_status_mapping_cache_and_invalidation() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        assert_eq!(
            antigravity_stored_credential_to_auth_status(AntigravityStoredCredentialStatus::Present),
            "authenticated"
        );
        assert_eq!(
            antigravity_stored_credential_to_auth_status(AntigravityStoredCredentialStatus::NotFound),
            "not_authenticated"
        );
        assert_eq!(
            antigravity_stored_credential_to_auth_status(AntigravityStoredCredentialStatus::Unknown),
            "unknown"
        );

        let state = AntigravityAuthState::new();
        let calls = AtomicUsize::new(0);
        let mut status = AntigravityCliPreflightStatus {
            is_dev_channel: true,
            installed: true,
            install_supported: false,
            path: Some("C:\\agy\\agy.exe".to_string()),
            path_source: Some("path".to_string()),
            sha256: None,
            installed_version: Some("1.5.24".to_string()),
            readiness: "available".to_string(),
            auth_status: "unknown".to_string(),
            auth_check_supported: false,
            auth_checked_at: None,
            auth_generation: 0,
            status_generation: 0,
            latest_check_supported: true,
            latest_version: None,
            update_available: false,
            latest_checked_at: None,
            latest_check_error: None,
            outcome_unknown: None,
            effective_home: Some("C:\\Users\\Test\\.gemini\\antigravity-cli".to_string()),
            status_checked_at: None,
            can_launch_login: true,
            reasons: Vec::new(),
            profile_retention_notice: String::new(),
        };

        // 1. Initial call (refresh=false) queries credential presence and caches result
        apply_windows_stored_credential_auth_status_with(&mut status, &state, false, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::Present
        });
        assert!(status.auth_check_supported);
        assert_eq!(status.auth_status, "authenticated");
        assert!(status.auth_checked_at.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 2. Second call (refresh=false) hits TTL cache without re-querying
        let mut status2 = status.clone();
        status2.auth_status = "unknown".to_string();
        status2.auth_checked_at = None;
        status2.auth_check_supported = false;
        apply_windows_stored_credential_auth_status_with(&mut status2, &state, false, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::NotFound
        });
        assert!(status2.auth_check_supported);
        assert_eq!(status2.auth_status, "authenticated");
        assert_eq!(status2.auth_checked_at, status.auth_checked_at);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 3. Explicit refresh (refresh=true) bypasses cache and updates status
        apply_windows_stored_credential_auth_status_with(&mut status2, &state, true, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::NotFound
        });
        assert!(status2.auth_check_supported);
        assert_eq!(status2.auth_status, "not_authenticated");
        assert!(status2.auth_checked_at.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 4. After invalidate() (e.g. launch_cli_auth), next refresh=false re-queries
        state.invalidate();
        apply_windows_stored_credential_auth_status_with(&mut status2, &state, false, || {
            calls.fetch_add(1, Ordering::SeqCst);
            AntigravityStoredCredentialStatus::Unknown
        });
        assert!(status2.auth_check_supported);
        assert_eq!(status2.auth_status, "unknown");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    fn mock_node_prereq(installed: bool, node_ver: Option<&str>, npm_ver: Option<&str>) -> NodePrerequisiteStatus {
        NodePrerequisiteStatus {
            node_installed: installed,
            node_version: node_ver.map(str::to_string),
            node_major_version: node_ver.and_then(|v| v.split('.').next()?.parse::<u32>().ok()),
            node_path: if installed {
                Some(r"C:\Program Files\nodejs\node.exe".to_string())
            } else {
                None
            },
            npm_installed: npm_ver.is_some(),
            npm_version: npm_ver.map(str::to_string),
            npm_path: npm_ver.map(|_| r"C:\Users\Test\AppData\Roaming\npm\npm.cmd".to_string()),
            node_npm_ready: installed && npm_ver.is_some(),
            gemini_node_ready: installed && npm_ver.is_some(),
            message: None,
            npm_global_prefix: npm_ver.map(|_| r"C:\Users\Test\AppData\Roaming\npm".to_string()),
        }
    }

    #[test]
    fn test_winget_parsers_and_exit_code_classification_separate_winget_and_msi() {
        // Japanese localized winget list output with available update
        let ja_list = "\
名前             ID                 バージョン 利用可能 ソース
---------------------------------------------------------------
Node.js (LTS)    OpenJS.NodeJS.LTS  24.13.0    24.17.0  winget
";
        let entry = parse_winget_list_entry(ja_list, NODE_WINGET_PACKAGE_ID).unwrap();
        assert_eq!(entry.installed_version, "24.13.0");
        assert_eq!(entry.available_version.as_deref(), Some("24.17.0"));

        // English localized winget list output with no update
        let en_list = "\
Name             Id                 Version Source
--------------------------------------------------
Node.js (LTS)    OpenJS.NodeJS.LTS  24.17.0 winget
";
        let entry_en = parse_winget_list_entry(en_list, NODE_WINGET_PACKAGE_ID).unwrap();
        assert_eq!(entry_en.installed_version, "24.17.0");
        assert_eq!(entry_en.available_version, None);

        // Unrelated package (Current, not LTS) must not match exact LTS id
        let current_only = "Node.js OpenJS.NodeJS 25.0.0 winget\n";
        assert!(parse_winget_list_entry(current_only, NODE_WINGET_PACKAGE_ID).is_none());

        // Japanese & English winget show output
        let ja_show = "見つかりました Node.js (LTS) [OpenJS.NodeJS.LTS]\nバージョン: 24.17.0\n";
        assert_eq!(
            parse_winget_show_version(ja_show, NODE_WINGET_PACKAGE_ID).as_deref(),
            Some("24.17.0")
        );
        let en_show = "Found Node.js (LTS) [OpenJS.NodeJS.LTS]\nVersion: 24.17.0\n";
        assert_eq!(
            parse_winget_show_version(en_show, NODE_WINGET_PACKAGE_ID).as_deref(),
            Some("24.17.0")
        );

        // Exit code classification: distinct WinGet HRESULTs vs MSI/Win32 exit codes
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_SUCCESS), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Upgraded, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_SUCCESS_REBOOT_REQUIRED), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Upgraded, true)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WINGET_EXIT_UPDATE_NOT_APPLICABLE), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::AlreadyUpToDate, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_USER_CANCELLED), false, NodeWingetAction::Install),
            (NodeWingetActionOutcome::Cancelled, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WIN32_EXIT_CANCELLED), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Cancelled, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(HRESULT_ERROR_CANCELLED), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Cancelled, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WINGET_EXIT_INSTALL_ELEVATION_REQUIRED), false, NodeWingetAction::Install),
            (NodeWingetActionOutcome::ElevationRequired, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(WIN32_EXIT_ELEVATION_REQUIRED), false, NodeWingetAction::Install),
            (NodeWingetActionOutcome::ElevationRequired, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(Some(MSI_EXIT_ANOTHER_INSTALL_IN_PROGRESS), false, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::Failed, false)
        );
        assert_eq!(
            classify_winget_action_exit_code(None, true, NodeWingetAction::Upgrade),
            (NodeWingetActionOutcome::OutcomeUnknown, false)
        );
    }

    #[tokio::test]
    async fn test_check_node_winget_status_matrix() {
        let fake_winget = PathBuf::from(r"C:\Fake\winget.exe");

        // 1. WinGet unavailable
        let unavail = check_node_winget_status_with(
            None,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_args, _| async { unreachable!() },
        )
        .await;
        assert_eq!(unavail.status, NodeWingetCheckStatus::WingetUnavailable);
        assert!(!unavail.winget_available);
        assert!(unavail.fallback_download_recommended);

        // 2. Update available via winget list
        let update = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |args, _| async move {
                assert_eq!(args[0], "list");
                assert!(!args.contains(&"--all".to_string()));
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: "Node.js (LTS) OpenJS.NodeJS.LTS 24.13.0 24.17.0 winget\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(update.status, NodeWingetCheckStatus::UpdateAvailable);
        assert_eq!(update.installed_version.as_deref(), Some("24.13.0"));
        assert_eq!(update.available_version.as_deref(), Some("24.17.0"));
        assert!(update.can_upgrade);
        assert!(!update.can_install);

        // 3. Up to date
        let uptodate = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(true, Some("24.17.0"), Some("11.13.0")) },
            |args, _| async move {
                if args[0] == "list" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "Node.js (LTS) OpenJS.NodeJS.LTS 24.17.0 winget\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    Ok(WingetCommandOutput {
                        exit_code: Some(WINGET_EXIT_UPDATE_NOT_APPLICABLE),
                        stdout: String::new(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(uptodate.status, NodeWingetCheckStatus::UpToDate);
        assert!(!uptodate.can_upgrade);

        // 4. Unmanaged install (node installed, not listed under OpenJS.NodeJS.LTS)
        let unmanaged = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: "No installed package found matching input criteria.\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(unmanaged.status, NodeWingetCheckStatus::UnmanagedInstall);
        assert!(!unmanaged.can_upgrade);
        assert!(unmanaged.fallback_download_recommended);

        // 5. Not installed -> show returns target LTS version
        let missing = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(false, None, None) },
            |args, _| async move {
                if args[0] == "list" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "No installed package found.\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args[0], "show");
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "Found Node.js (LTS) [OpenJS.NodeJS.LTS]\nVersion: 24.17.0\n"
                            .to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(missing.status, NodeWingetCheckStatus::NotInstalled);
        assert!(missing.can_install);
        assert_eq!(missing.available_version.as_deref(), Some("24.17.0"));

        // 6. Timeout -> CheckFailed
        let timed_out = check_node_winget_status_with(
            Some(&fake_winget),
            || async { mock_node_prereq(false, None, None) },
            |_args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: true,
                })
            },
        )
        .await;
        assert_eq!(timed_out.status, NodeWingetCheckStatus::CheckFailed);
        assert!(timed_out.fallback_download_recommended);
    }

    #[tokio::test]
    async fn test_run_node_winget_action_guards_busy_unmanaged_and_path_restart() {
        let fake_winget = PathBuf::from(r"C:\Fake\winget.exe");
        let lock = std::sync::atomic::AtomicBool::new(false);

        // 1. Reject arbitrary package IDs
        let err = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Install,
            "Evil.Package",
            &lock,
            || async { mock_node_prereq(false, None, None) },
            |_args, _| async { unreachable!() },
            || async { None },
        )
        .await
        .unwrap_err();
        assert!(err.contains("OpenJS.NodeJS.LTS"));

        // 2. Reject concurrent execution when already in-flight
        lock.store(true, Ordering::SeqCst);
        let busy = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Upgrade,
            NODE_WINGET_PACKAGE_ID,
            &lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_args, _| async { unreachable!() },
            || async { None },
        )
        .await
        .unwrap();
        assert_eq!(busy.outcome, NodeWingetActionOutcome::Busy);
        lock.store(false, Ordering::SeqCst);

        // 3. Refuse upgrade when existing Node.js is unmanaged
        let unmanaged = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Upgrade,
            NODE_WINGET_PACKAGE_ID,
            &lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |args, _| async move {
                assert_eq!(args[0], "list");
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: "No installed package found.\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
            || async { None },
        )
        .await
        .unwrap();
        assert_eq!(unmanaged.outcome, NodeWingetActionOutcome::UnmanagedInstall);

        // 4. Fresh install where running process PATH is stale -> fallback node.exe version + restart_recommended = true
        let installed = run_node_winget_action_with(
            Some(&fake_winget),
            NodeWingetAction::Install,
            NODE_WINGET_PACKAGE_ID,
            &lock,
            || async { mock_node_prereq(false, None, None) },
            |args, _| async move {
                assert!(!args.contains(&"--all".to_string()));
                if args[0] == "list" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "No installed package found.\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args[0], "install");
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "Successfully installed\n".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
            || async { Some("24.17.0".to_string()) },
        )
        .await
        .unwrap();
        assert_eq!(installed.outcome, NodeWingetActionOutcome::Installed);
        assert_eq!(installed.after_node_version.as_deref(), Some("24.17.0"));
        assert!(installed.restart_recommended);
    }

    #[test]
    fn test_evaluate_npm_node_compatibility_fail_closed_and_or_ranges() {
        let range = "^20.17.0 || >=22.9.0";
        assert!(evaluate_npm_node_compatibility("20.17.0", Some(range)));
        assert!(evaluate_npm_node_compatibility("20.19.1", Some(range)));
        assert!(evaluate_npm_node_compatibility("22.9.0", Some(range)));
        assert!(evaluate_npm_node_compatibility("24.13.0", Some(range)));
        assert!(!evaluate_npm_node_compatibility("20.16.0", Some(range)));
        assert!(!evaluate_npm_node_compatibility("21.7.3", Some(range)));
        assert!(!evaluate_npm_node_compatibility("18.20.4", Some(range)));

        // Space-separated AND bounds
        assert!(evaluate_npm_node_compatibility("22.1.0", Some(">=22.0.0 <23.0.0")));
        assert!(evaluate_npm_node_compatibility("22.1.0", Some(">= 22.0.0 < 23.0.0")));
        assert!(!evaluate_npm_node_compatibility("23.0.0", Some(">=22.0.0 <23.0.0")));

        // Fail closed on missing or unparseable engines.node / node_version
        assert!(!evaluate_npm_node_compatibility("24.13.0", None));
        assert!(!evaluate_npm_node_compatibility("24.13.0", Some("")));
        assert!(!evaluate_npm_node_compatibility("24.13.0", Some("not-a-semver-range")));
        assert!(!evaluate_npm_node_compatibility("not-a-version", Some(range)));
    }

    #[test]
    fn test_parse_npm_latest_metadata_formats() {
        // Object format
        let obj = parse_npm_latest_metadata(
            r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#,
        )
        .expect("object format should parse");
        assert_eq!(obj.0, "11.13.0");
        assert_eq!(obj.1.as_deref(), Some("^20.17.0 || >=22.9.0"));

        // Single-element array format (npm v12+)
        let arr = parse_npm_latest_metadata(
            r#"[{"_id":"npm@12.2.3","version":"12.2.3","engines":{"node":"^22.22.2 || ^24.15.0 || >=26.0.0"}}]"#,
        )
        .expect("single-element array format should parse");
        assert_eq!(arr.0, "12.2.3");
        assert_eq!(arr.1.as_deref(), Some("^22.22.2 || ^24.15.0 || >=26.0.0"));

        // Single-element array without engines.node
        let arr_no_engines = parse_npm_latest_metadata(r#"[{"version":"12.2.3"}]"#)
            .expect("single-element array without engines.node should parse");
        assert_eq!(arr_no_engines.0, "12.2.3");
        assert_eq!(arr_no_engines.1, None);

        // Reject empty array, multi-item array, and non-object element array
        assert!(parse_npm_latest_metadata("[]").is_err());
        assert!(
            parse_npm_latest_metadata(r#"[{"version":"12.2.2"},{"version":"12.2.3"}]"#).is_err()
        );
        assert!(parse_npm_latest_metadata(r#"["12.2.3"]"#).is_err());
    }

    #[tokio::test]
    async fn test_check_npm_latest_status_matrix() {
        // 1. Node or npm missing
        let missing = check_npm_latest_status_with(
            || async { mock_node_prereq(false, None, None) },
            |_, _, _| async { unreachable!() },
        )
        .await;
        assert_eq!(missing.status, NpmUpdateCheckStatus::NodeOrNpmMissing);
        assert!(!missing.can_upgrade);

        // 2. Up to date
        let uptodate = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.13.0")) },
            |_p, args, _| async move {
                assert_eq!(args, vec!["view", "npm@latest", "--json"]);
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(uptodate.status, NpmUpdateCheckStatus::UpToDate);
        assert!(!uptodate.can_upgrade);

        // 3. Update available and compatible
        let avail = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(avail.status, NpmUpdateCheckStatus::UpdateAvailable);
        assert!(avail.can_upgrade);
        assert_eq!(avail.latest_version.as_deref(), Some("11.13.0"));

        // 4. Update available but Node.js incompatible -> fail closed (can_upgrade = false)
        let incompat = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("18.19.0"), Some("10.2.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(incompat.status, NpmUpdateCheckStatus::NodeIncompatible);
        assert!(!incompat.can_upgrade);
        assert_eq!(incompat.required_node_engines.as_deref(), Some("^20.17.0 || >=22.9.0"));

        // 5. Timeout -> CheckFailed
        let timed_out = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: None,
                    stdout: String::new(),
                    stderr: "timed out".to_string(),
                    timed_out: true,
                })
            },
        )
        .await;
        assert_eq!(timed_out.status, NpmUpdateCheckStatus::CheckFailed);
        assert!(!timed_out.can_upgrade);

        // 6. Array format (npm v12+) update available and compatible
        let array_avail = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("26.14.0"), Some("12.2.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"[{"version":"12.2.3","engines":{"node":"^22.22.2 || ^24.15.0 || >=26.0.0"}}]"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(array_avail.status, NpmUpdateCheckStatus::UpdateAvailable);
        assert!(array_avail.can_upgrade);
        assert_eq!(array_avail.latest_version.as_deref(), Some("12.2.3"));

        // 7. Array format with missing engines.node -> fail closed (NodeIncompatible, can_upgrade = false)
        let array_missing_engines = check_npm_latest_status_with(
            || async { mock_node_prereq(true, Some("26.14.0"), Some("12.2.0")) },
            |_p, _args, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"[{"version":"12.2.3"}]"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(
            array_missing_engines.status,
            NpmUpdateCheckStatus::NodeIncompatible
        );
        assert!(!array_missing_engines.can_upgrade);
        assert_eq!(array_missing_engines.required_node_engines, None);
    }

    #[tokio::test]
    async fn test_run_npm_latest_upgrade_guards_compatibility_busy_elevation_and_reverification() {
        let shared_lock = std::sync::atomic::AtomicBool::new(false);

        // 1. Busy when shared lock is held
        shared_lock.store(true, Ordering::SeqCst);
        let busy = run_npm_latest_upgrade_with(
            &shared_lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, _args, _| async { unreachable!() },
        )
        .await;
        assert_eq!(busy.outcome, NpmUpgradeOutcome::Busy);
        shared_lock.store(false, Ordering::SeqCst);

        // 2. Reject pre-execution when Node.js is incompatible (must NOT run npm install)
        let incompat = run_npm_latest_upgrade_with(
            &shared_lock,
            || async { mock_node_prereq(true, Some("18.19.0"), Some("10.2.0")) },
            |_p, args, _| async move {
                assert_eq!(args[0], "view");
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
        )
        .await;
        assert_eq!(incompat.outcome, NpmUpgradeOutcome::NodeIncompatible);

        // 3. EACCES -> ElevationRequired
        let elev = run_npm_latest_upgrade_with(
            &shared_lock,
            || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
            |_p, args, _| async move {
                if args[0] == "view" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args, vec!["install", "-g", "npm@latest"]);
                    Ok(WingetCommandOutput {
                        exit_code: Some(1),
                        stdout: String::new(),
                        stderr: "npm error code EACCES".to_string(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(elev.outcome, NpmUpgradeOutcome::ElevationRequired);

        // 4. Exit 0 but post-upgrade npm version cannot be detected -> OutcomeUnknown (not Upgraded)
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let unverified = run_npm_latest_upgrade_with(
            &shared_lock,
            || {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n < 2 {
                        mock_node_prereq(true, Some("24.13.0"), Some("11.12.0"))
                    } else {
                        mock_node_prereq(true, Some("24.13.0"), None)
                    }
                }
            },
            |_p, args, _| async move {
                if args[0] == "view" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "changed 1 package".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(unverified.outcome, NpmUpgradeOutcome::OutcomeUnknown);

        // 5. Exit 0 and post-upgrade npm version detected -> Upgraded with refreshed version
        let ok_calls = std::sync::atomic::AtomicUsize::new(0);
        let upgraded = run_npm_latest_upgrade_with(
            &shared_lock,
            || {
                let n = ok_calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n < 2 {
                        mock_node_prereq(true, Some("24.13.0"), Some("11.12.0"))
                    } else {
                        mock_node_prereq(true, Some("24.13.0"), Some("11.13.0"))
                    }
                }
            },
            |_p, args, _| async move {
                if args[0] == "view" {
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: r#"{"version":"11.13.0","engines":{"node":"^20.17.0 || >=22.9.0"}}"#.to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                } else {
                    assert_eq!(args, vec!["install", "-g", "npm@latest"]);
                    Ok(WingetCommandOutput {
                        exit_code: Some(0),
                        stdout: "changed 1 package".to_string(),
                        stderr: String::new(),
                        timed_out: false,
                    })
                }
            },
        )
        .await;
        assert_eq!(upgraded.outcome, NpmUpgradeOutcome::Upgraded);
        assert_eq!(upgraded.before_npm_version.as_deref(), Some("11.12.0"));
        assert_eq!(upgraded.after_npm_version.as_deref(), Some("11.13.0"));
    }

    #[tokio::test]
    async fn test_node_winget_and_npm_upgrade_shared_lock_concurrency() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use tokio::sync::Notify;

        let shared_lock = Arc::new(AtomicBool::new(false));
        let fake_winget = PathBuf::from(r"C:\Fake\winget.exe");
        let winget_runner_hits = Arc::new(AtomicUsize::new(0));
        let npm_runner_hits = Arc::new(AtomicUsize::new(0));
        let entered_first = Arc::new(Notify::new());
        let release_first = Arc::new(Notify::new());

        let lock_w = shared_lock.clone();
        let hits_w = winget_runner_hits.clone();
        let entered_w = entered_first.clone();
        let release_w = release_first.clone();

        let winget_fut = async move {
            run_node_winget_action_with(
                Some(&fake_winget),
                NodeWingetAction::Upgrade,
                NODE_WINGET_PACKAGE_ID,
                &lock_w,
                || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
                move |args, _| {
                    let hits_w = hits_w.clone();
                    let entered_w = entered_w.clone();
                    let release_w = release_w.clone();
                    async move {
                        hits_w.fetch_add(1, Ordering::SeqCst);
                        if args[0] == "list" {
                            entered_w.notify_one();
                            release_w.notified().await;
                            Ok(WingetCommandOutput {
                                exit_code: Some(0),
                                stdout: "Node.js (LTS) OpenJS.NodeJS.LTS 24.13.0 24.17.0 winget\n".to_string(),
                                stderr: String::new(),
                                timed_out: false,
                            })
                        } else {
                            Ok(WingetCommandOutput {
                                exit_code: Some(0),
                                stdout: "Successfully installed\n".to_string(),
                                stderr: String::new(),
                                timed_out: false,
                            })
                        }
                    }
                },
                || async { None },
            )
            .await
            .unwrap()
        };

        let lock_n = shared_lock.clone();
        let hits_n = npm_runner_hits.clone();
        let entered_n = entered_first.clone();
        let release_n = release_first.clone();

        let npm_fut = async move {
            entered_n.notified().await;
            let res = run_npm_latest_upgrade_with(
                &lock_n,
                || async { mock_node_prereq(true, Some("24.13.0"), Some("11.12.0")) },
                move |_p, _args, _| {
                    let hits_n = hits_n.clone();
                    async move {
                        hits_n.fetch_add(1, Ordering::SeqCst);
                        Ok(WingetCommandOutput {
                            exit_code: Some(0),
                            stdout: String::new(),
                            stderr: String::new(),
                            timed_out: false,
                        })
                    }
                },
            )
            .await;
            release_n.notify_one();
            res
        };

        let (winget_res, npm_res) = tokio::join!(winget_fut, npm_fut);
        assert_eq!(winget_res.outcome, NodeWingetActionOutcome::Upgraded);
        assert_eq!(npm_res.outcome, NpmUpgradeOutcome::Busy);
        assert_eq!(npm_runner_hits.load(Ordering::SeqCst), 0);
        assert!(winget_runner_hits.load(Ordering::SeqCst) >= 1);
        assert!(!shared_lock.load(Ordering::SeqCst));
    }

    fn make_node_prereqs(installed: bool, node_path: Option<&str>, npm_prefix: Option<&str>) -> NodePrerequisiteStatus {
        NodePrerequisiteStatus {
            node_installed: installed,
            node_version: if installed { Some("16.17.1".to_string()) } else { None },
            node_major_version: if installed { Some(16) } else { None },
            node_path: node_path.map(str::to_string),
            npm_installed: installed,
            npm_version: if installed { Some("8.15.0".to_string()) } else { None },
            npm_path: if installed {
                Some(r"C:\Program Files\nodejs\npm.cmd".to_string())
            } else {
                None
            },
            node_npm_ready: installed,
            gemini_node_ready: false,
            message: None,
            npm_global_prefix: npm_prefix.map(str::to_string),
        }
    }

    #[test]
    fn test_msiexec_uninstall_string_strict_tokenizer_and_parser() {
        let valid = r#""C:\Windows\System32\msiexec.exe" /I{12345678-1234-1234-1234-1234567890AB}"#;
        assert_eq!(
            parse_msiexec_product_code_with_sysroot(valid, Some(r"C:\Windows")).unwrap(),
            "{12345678-1234-1234-1234-1234567890AB}"
        );
        let bare = r#"MsiExec.exe /x {abcdef12-3456-7890-abcd-ef1234567890} /passive"#;
        assert_eq!(
            parse_msiexec_product_code_with_sysroot(bare, Some(r"C:\Windows")).unwrap(),
            "{ABCDEF12-3456-7890-ABCD-EF1234567890}"
        );
        // Reject malformed quotes, backslash before quote, shell operators, non-msiexec, extra props
        assert!(parse_msiexec_product_code_with_sysroot(r#""C:\Windows\System32\msiexec.exe /I{12345678-1234-1234-1234-1234567890AB}"#, Some(r"C:\Windows")).is_err());
        assert!(parse_msiexec_product_code_with_sysroot(r#""C:\Windows\System32\"msiexec.exe" /I{12345678-1234-1234-1234-1234567890AB}"#, Some(r"C:\Windows")).is_err());
        assert!(parse_msiexec_product_code_with_sysroot(r#"msiexec.exe /I{12345678-1234-1234-1234-1234567890AB} & calc.exe"#, Some(r"C:\Windows")).is_err());
        assert!(parse_msiexec_product_code_with_sysroot(r#"C:\Temp\msiexec.exe /I{12345678-1234-1234-1234-1234567890AB}"#, Some(r"C:\Windows")).is_err());
        assert!(parse_msiexec_product_code_with_sysroot(r#"msiexec.exe /I{12345678-1234-1234-1234-1234567890AB} ALLUSERS=1"#, Some(r"C:\Windows")).is_err());
        assert!(parse_msiexec_product_code_with_sysroot(r#"msiexec.exe /I{12345678-1234-1234-1234-1234567890AB} /X{12345678-1234-1234-1234-1234567890AC}"#, Some(r"C:\Windows")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn test_validate_and_select_msi_entry_strict_checks() {
        let valid_guid = "{11111111-2222-3333-4444-555555555555}";
        let valid_entry = MsiUninstallRegistryEntry {
            subkey_name: valid_guid.to_string(),
            display_name: Some("Node.js".to_string()),
            publisher: Some("OpenJS Foundation".to_string()),
            windows_installer: Some(1),
            uninstall_string: Some(format!("MsiExec.exe /I{valid_guid}")),
            quiet_uninstall_string: None,
            install_location: Some(r"C:\Program Files\nodejs\".to_string()),
        };
        let node_path = Path::new(r"C:\Program Files\nodejs\node.exe");
        assert_eq!(
            validate_and_select_msi_entry(&[valid_entry.clone()], Some(node_path)),
            Ok(Some(valid_guid.to_string()))
        );

        // Wrong publisher -> rejected (Ok(None))
        let wrong_pub = MsiUninstallRegistryEntry {
            publisher: Some("Fake Publisher".to_string()),
            ..valid_entry.clone()
        };
        assert_eq!(validate_and_select_msi_entry(&[wrong_pub], Some(node_path)), Ok(None));

        // WindowsInstaller != 1 -> rejected
        let non_msi = MsiUninstallRegistryEntry {
            windows_installer: Some(0),
            ..valid_entry.clone()
        };
        assert_eq!(validate_and_select_msi_entry(&[non_msi], Some(node_path)), Ok(None));

        // Mismatched subkey GUID -> rejected
        let mismatched_subkey = MsiUninstallRegistryEntry {
            subkey_name: "{99999999-2222-3333-4444-555555555555}".to_string(),
            ..valid_entry.clone()
        };
        assert_eq!(validate_and_select_msi_entry(&[mismatched_subkey], Some(node_path)), Ok(None));

        // Malformed secondary QuietUninstallString -> rejected
        let malformed_quiet = MsiUninstallRegistryEntry {
            quiet_uninstall_string: Some(r#"C:\evil\tool.exe /x"#.to_string()),
            ..valid_entry.clone()
        };
        assert_eq!(validate_and_select_msi_entry(&[malformed_quiet], Some(node_path)), Ok(None));

        // Duplicate identical entries (e.g. registry view) deduplicate cleanly
        assert_eq!(
            validate_and_select_msi_entry(&[valid_entry.clone(), valid_entry.clone()], Some(node_path)),
            Ok(Some(valid_guid.to_string()))
        );

        // Multiple distinct valid MSIs -> AmbiguousInstall
        let second_guid = "{22222222-2222-3333-4444-555555555555}";
        let second_entry = MsiUninstallRegistryEntry {
            subkey_name: second_guid.to_string(),
            uninstall_string: Some(format!("MsiExec.exe /I{second_guid}")),
            ..valid_entry
        };
        let err = validate_and_select_msi_entry(&[
            MsiUninstallRegistryEntry {
                subkey_name: valid_guid.to_string(),
                display_name: Some("Node.js".to_string()),
                publisher: Some("Node.js Foundation".to_string()),
                windows_installer: Some(1),
                uninstall_string: Some(format!("MsiExec.exe /I{valid_guid}")),
                quiet_uninstall_string: None,
                install_location: None,
            },
            second_entry,
        ], Some(node_path)).unwrap_err();
        assert_eq!(err.0, NodeNpmUninstallOutcome::AmbiguousInstall);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn test_run_node_npm_uninstall_winget_msi_and_guards() {
        let lock = std::sync::atomic::AtomicBool::new(false);
        let installed_prereq = make_node_prereqs(true, Some(r"C:\Program Files\nodejs\node.exe"), None);
        let absent_prereq = make_node_prereqs(false, None, None);

        // 1. WinGet unavailable -> fail closed, do not fall back to MSI
        let msi_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let msi_called_c = msi_called.clone();
        let res_unavail = run_node_npm_uninstall_with(
            true,
            false,
            NodeNpmUninstallOptions::default(),
            &lock,
            || {
                let p = installed_prereq.clone();
                async move { p }
            },
            |_, _| async { Ok(WingetCommandOutput { exit_code: Some(0), stdout: String::new(), stderr: String::new(), timed_out: false }) },
            move || {
                msi_called_c.store(true, Ordering::SeqCst);
                async { Ok(Vec::new()) }
            },
            |_, _| async { unreachable!() },
            |_, _| (false, None),
        ).await.unwrap();
        assert_eq!(res_unavail.outcome, NodeNpmUninstallOutcome::Failed);
        assert!(!msi_called.load(Ordering::SeqCst));

        // 2. WinGet query failure -> fail closed, no MSI fallback
        let res_qfail = run_node_npm_uninstall_with(
            true,
            true,
            NodeNpmUninstallOptions::default(),
            &lock,
            || {
                let p = installed_prereq.clone();
                async move { p }
            },
            |_, _| async { Ok(WingetCommandOutput { exit_code: Some(1), stdout: String::new(), stderr: "source error".to_string(), timed_out: false }) },
            move || {
                msi_called.store(true, Ordering::SeqCst);
                async { Ok(Vec::new()) }
            },
            |_, _| async { unreachable!() },
            |_, _| (false, None),
        ).await.unwrap();
        assert_eq!(res_qfail.outcome, NodeNpmUninstallOutcome::Failed);

        // 3. Both OpenJS.NodeJS.LTS and OpenJS.NodeJS installed -> AmbiguousInstall
        let res_both = run_node_npm_uninstall_with(
            true,
            true,
            NodeNpmUninstallOptions::default(),
            &lock,
            || {
                let p = installed_prereq.clone();
                async move { p }
            },
            |args, _| async move {
                let id = args.windows(2).find(|w| w[0] == "--id").map(|w| w[1].clone()).unwrap_or_default();
                Ok(WingetCommandOutput {
                    exit_code: Some(0),
                    stdout: format!("Name Id Version\nNode.js {id} 22.12.0\n"),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
            || async { Ok(Vec::new()) },
            |_, _| async { unreachable!() },
            |_, _| (false, None),
        ).await.unwrap();
        assert_eq!(res_both.outcome, NodeNpmUninstallOutcome::AmbiguousInstall);

        // 4. WinGet ConfirmedAbsent + valid MSI -> runs msiexec, cleans npm, sets restart_recommended if still on PATH
        let call_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cc = call_count.clone();
        let cleanup_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cl_c = cleanup_called.clone();
        let res_msi = run_node_npm_uninstall_with(
            true,
            true,
            NodeNpmUninstallOptions::default(),
            &lock,
            move || {
                let n = cc.fetch_add(1, Ordering::SeqCst);
                let p = if n == 0 { installed_prereq.clone() } else { absent_prereq.clone() };
                async move { p }
            },
            |_, _| async {
                Ok(WingetCommandOutput {
                    exit_code: Some(WINGET_EXIT_NO_APPLICATIONS_FOUND),
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
            || async {
                Ok(vec![MsiUninstallRegistryEntry {
                    subkey_name: "{11111111-2222-3333-4444-555555555555}".to_string(),
                    display_name: Some("Node.js".to_string()),
                    publisher: Some("Node.js Foundation".to_string()),
                    windows_installer: Some(1),
                    uninstall_string: Some("MsiExec.exe /I{11111111-2222-3333-4444-555555555555}".to_string()),
                    quiet_uninstall_string: None,
                    install_location: Some(r"C:\Program Files\nodejs".to_string()),
                }])
            },
            |guid, _| async move {
                assert_eq!(guid, "{11111111-2222-3333-4444-555555555555}");
                Ok(WingetCommandOutput {
                    exit_code: Some(MSI_EXIT_SUCCESS),
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                })
            },
            move |_, opts| {
                assert!(opts.clean_global_npm);
                assert!(!opts.clean_npm_cache_and_packages);
                cl_c.store(true, Ordering::SeqCst);
                (true, None)
            },
        ).await.unwrap();
        assert_eq!(res_msi.outcome, NodeNpmUninstallOutcome::Uninstalled);
        assert_eq!(res_msi.method, "msi");
        assert!(res_msi.npm_cleaned);
        assert!(!res_msi.restart_recommended);
        assert!(cleanup_called.load(Ordering::SeqCst));
    }

    #[test]
    fn test_cleanup_user_npm_artifacts_boundaries_and_preserves_other_packages() {
        let tmp = tempfile::tempdir().unwrap();
        let roaming = tmp.path().join("Roaming");
        let local = tmp.path().join("Local");
        let npm_dir = roaming.join("npm");
        let codex_dir = npm_dir.join("node_modules").join("@openai").join("codex");
        let npm_pkg_dir = npm_dir.join("node_modules").join("npm");
        let roaming_cache = roaming.join("npm-cache");
        let local_cache = local.join("npm-cache");
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::create_dir_all(&npm_pkg_dir).unwrap();
        std::fs::create_dir_all(&roaming_cache).unwrap();
        std::fs::create_dir_all(&local_cache).unwrap();
        std::fs::write(npm_dir.join("npm.cmd"), "echo npm").unwrap();
        std::fs::write(npm_dir.join("npx.cmd"), "echo npx").unwrap();
        std::fs::write(npm_pkg_dir.join("index.js"), "npm").unwrap();
        std::fs::write(codex_dir.join("index.js"), "codex").unwrap();

        // 1. Custom prefix outside %APPDATA%\npm is rejected
        let custom_prefix = tmp.path().join("CustomNpm");
        std::fs::create_dir_all(&custom_prefix).unwrap();
        let (cleaned_custom, detail_custom) = cleanup_user_npm_artifacts_with_roots(
            Some(&custom_prefix),
            Some(&roaming),
            Some(&local),
            NodeNpmUninstallOptions {
                clean_global_npm: true,
                clean_npm_cache_and_packages: false,
            },
        );
        assert!(!cleaned_custom);
        assert!(detail_custom.unwrap().contains("outside"));
        assert!(npm_dir.join("npm.cmd").exists());

        // 2. clean_global_npm=true deletes only npm shims and node_modules/npm, preserving @openai/codex
        let (cleaned_default, detail_default) = cleanup_user_npm_artifacts_with_roots(
            Some(&npm_dir),
            Some(&roaming),
            Some(&local),
            NodeNpmUninstallOptions {
                clean_global_npm: true,
                clean_npm_cache_and_packages: false,
            },
        );
        assert!(cleaned_default);
        assert!(detail_default.is_none());
        assert!(!npm_dir.join("npm.cmd").exists());
        assert!(!npm_dir.join("npx.cmd").exists());
        assert!(!npm_pkg_dir.exists());
        assert!(codex_dir.join("index.js").exists());
        assert!(local_cache.exists());

        // 3. clean_npm_cache_and_packages=true removes %APPDATA%\npm and both caches
        let (cleaned_all, detail_all) = cleanup_user_npm_artifacts_with_roots(
            Some(&npm_dir),
            Some(&roaming),
            Some(&local),
            NodeNpmUninstallOptions {
                clean_global_npm: true,
                clean_npm_cache_and_packages: true,
            },
        );
        assert!(cleaned_all);
        assert!(detail_all.is_none());
        assert!(!npm_dir.exists());
        assert!(!roaming_cache.exists());
        assert!(!local_cache.exists());
    }

    #[test]
    fn test_save_dsh_api_key_validation_redaction_and_persistence() {
        let _lock = TEST_OVERRIDE_LOCK.lock().unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let state_file = temp_dir.path().join("cli_tools_state.json");
        set_state_file_override(Some(state_file.clone()));
        struct CleanupGuard;
        impl Drop for CleanupGuard {
            fn drop(&mut self) {
                set_state_file_override(None);
            }
        }
        let _guard = CleanupGuard;

        // 1. Reject reserved/system env var names without mutating state or calling callbacks
        for blocked in ["PATH", "path", "COMSPEC", "SystemRoot", "TEMP", "USERPROFILE", "CODEX_HOME", "HTTP_PROXY"] {
            let called = std::sync::atomic::AtomicBool::new(false);
            let err = save_dsh_api_key_with(
                blocked,
                "sk-secret-123456",
                |_, _| {
                    called.store(true, Ordering::SeqCst);
                    Ok(())
                },
                |_, _| {
                    called.store(true, Ordering::SeqCst);
                },
            )
            .unwrap_err();
            assert!(err.contains("reserved"));
            assert!(!called.load(Ordering::SeqCst));
            assert!(!state_file.exists());
        }

        // 2. Reject invalid syntax or empty key
        assert!(validate_dsh_api_key_env_name("").is_err());
        assert!(validate_dsh_api_key_env_name("123_BAD").is_err());
        assert!(validate_dsh_api_key_env_name("BAD-NAME").is_err());
        assert!(save_dsh_api_key_with("DEEPSEEK_API_KEY", "   ", |_, _| Ok(()), |_, _| {}).is_err());

        // 3. Valid save persists env var name in state, sets process env, and calls persist
        let secret = "sk-test-secret-abcdef";
        let persisted_pair = std::sync::Mutex::new(None::<(String, String)>);
        let process_pair = std::sync::Mutex::new(None::<(String, String)>);
        let ok_res = save_dsh_api_key_with(
            "deepseek_api_key",
            &format!("  {secret}  "),
            |k, v| {
                *persisted_pair.lock().unwrap() = Some((k.to_string(), v.to_string()));
                Ok(())
            },
            |k, v| {
                *process_pair.lock().unwrap() = Some((k.to_string(), v.to_string()));
            },
        )
        .unwrap();
        assert_eq!(ok_res.env_var_name, "DEEPSEEK_API_KEY");
        assert!(ok_res.persisted);
        assert!(ok_res.warning.is_none());
        assert_eq!(
            persisted_pair.lock().unwrap().as_ref().unwrap(),
            &("DEEPSEEK_API_KEY".to_string(), secret.to_string())
        );
        assert_eq!(
            process_pair.lock().unwrap().as_ref().unwrap(),
            &("DEEPSEEK_API_KEY".to_string(), secret.to_string())
        );
        assert_eq!(effective_dsh_api_key_env_var(), "DEEPSEEK_API_KEY");

        // 4. Persistence failure must redact raw secret in warning
        let fail_res = save_dsh_api_key_with(
            "CUSTOM_DSH_KEY",
            secret,
            |_, _| Err(format!("registry write failed for value {secret}")),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(fail_res.env_var_name, "CUSTOM_DSH_KEY");
        assert!(!fail_res.persisted);
        let warning = fail_res.warning.unwrap();
        assert!(!warning.contains(secret));
        assert!(warning.contains("[REDACTED_SECRET]"));
        assert_eq!(effective_dsh_api_key_env_var(), "CUSTOM_DSH_KEY");
    }

    #[test]
    fn test_collect_unix_search_path_dirs_prefers_existing_and_appends_homebrew_and_nvm_desc() {
        let dir = tempfile::tempdir().unwrap();
        let existing_dir = dir.path().join("existing-bin");
        let brew_root = dir.path().join("homebrew");
        let brew_bin = brew_root.join("bin");
        let brew_node20 = brew_root.join("opt").join("node@20").join("bin");
        let brew_node24 = brew_root.join("opt").join("node@24").join("bin");
        let home = dir.path().join("home");
        let local_bin = home.join(".local").join("bin");
        let nvm_v20 = home.join(".nvm").join("versions").join("node").join("v20.11.0").join("bin");
        let nvm_v24 = home.join(".nvm").join("versions").join("node").join("v24.2.0").join("bin");

        for p in [
            &existing_dir,
            &brew_bin,
            &brew_node20,
            &brew_node24,
            &local_bin,
            &nvm_v20,
            &nvm_v24,
        ] {
            std::fs::create_dir_all(p).unwrap();
        }

        let existing_path = std::env::join_paths([&existing_dir, &brew_bin]).unwrap();
        let resolved = collect_unix_search_path_dirs(
            Some(existing_path.as_os_str()),
            Some(&home),
            &[brew_root],
        );

        // Existing PATH entries keep top precedence and are deduplicated
        assert_eq!(resolved[0], existing_dir);
        assert_eq!(resolved[1], brew_bin);
        assert_eq!(resolved.iter().filter(|p| *p == &brew_bin).count(), 1);

        // Versioned Homebrew node@* formulas are appended descending (node@24 before node@20)
        let pos_24 = resolved.iter().position(|p| p == &brew_node24).unwrap();
        let pos_20 = resolved.iter().position(|p| p == &brew_node20).unwrap();
        assert!(pos_24 < pos_20);

        // Home-relative dirs and nvm versions (descending) are included
        assert!(resolved.contains(&local_bin));
        let nvm_pos_24 = resolved.iter().position(|p| p == &nvm_v24).unwrap();
        let nvm_pos_20 = resolved.iter().position(|p| p == &nvm_v20).unwrap();
        assert!(nvm_pos_24 < nvm_pos_20);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_query_macos_antigravity_token_presence_at() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert_eq!(
            query_macos_antigravity_token_presence_at(None),
            AntigravityStoredCredentialStatus::Unknown
        );
        assert_eq!(
            query_macos_antigravity_token_presence_at(Some(home)),
            AntigravityStoredCredentialStatus::NotFound
        );

        let token_dir = home.join(".gemini").join("antigravity-cli");
        std::fs::create_dir_all(&token_dir).unwrap();
        let token_path = token_dir.join("antigravity-oauth-token");

        std::fs::write(&token_path, b"").unwrap();
        assert_eq!(
            query_macos_antigravity_token_presence_at(Some(home)),
            AntigravityStoredCredentialStatus::NotFound
        );

        std::fs::write(&token_path, b"placeholder").unwrap();
        assert_eq!(
            query_macos_antigravity_token_presence_at(Some(home)),
            AntigravityStoredCredentialStatus::Present
        );

        std::fs::remove_file(&token_path).unwrap();
        let target = dir.path().join("other");
        std::fs::write(&target, b"placeholder").unwrap();
        std::os::unix::fs::symlink(&target, &token_path).unwrap();
        assert_eq!(
            query_macos_antigravity_token_presence_at(Some(home)),
            AntigravityStoredCredentialStatus::Unknown
        );
    }
