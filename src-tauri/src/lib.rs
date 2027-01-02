pub mod asr_runtime_support;
pub mod character_dict;
pub mod cli_tools;
pub mod commands;
pub mod dictionary;
pub mod envstore;
pub mod google_cloud;
pub mod google_oauth;
pub mod gpu_lock;
pub mod llm;
#[cfg(target_os = "macos")]
pub mod local_asr_macos;
pub mod log;
pub mod mcp_api_settings;
pub mod merge;
pub mod ollama_runtime;
pub mod pipeline;
pub mod process_runner;
pub mod project;
pub mod scraper;
pub mod srt;
pub mod transcript;
pub mod translation;
pub mod web_search;

pub use asr_runtime_support::{
    local_asr_operation_lock, new_hidden_std_command, new_hidden_tokio_command,
    parse_ollama_version, tail_stderr, validate_engine_status_for_transcribe, ContainerPresence,
    DockerError, DockerRuntime, DockerStatus, LocalAsrEngineStatus, LocalAsrProgress, LogStreams,
};

use commands::project::AppState;
use envstore::EnvStoreState;
use tauri::Manager;

pub fn run() {
    #[cfg(not(windows))]
    cli_tools::ensure_unix_process_path();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // Load persisted env vars into process env, migrate MCP provider keys to OS credential store,
            // and keep MCP provider keys out of in-memory EnvStoreState.
            let mut store = envstore::load_into_process(&app.handle().clone());
            mcp_api_settings::migrate_and_load_keys(&app.handle().clone());
            envstore::strip_mcp_provider_keys(&mut store);
            app.manage(EnvStoreState(std::sync::Mutex::new(store)));

            // Restore active env var name from settings.json
            let app_state = AppState::default();
            let dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            let settings_path = dir.join("settings.json");
            if settings_path.exists() {
                if let Ok(data) = std::fs::read_to_string(&settings_path) {
                    if let Ok(settings) = serde_json::from_str::<serde_json::Value>(&data) {
                        if let Some(name) = settings["active_env_var"].as_str() {
                            if !name.is_empty() {
                                let mut active = app_state.active_env_var.lock().unwrap();
                                *active = Some(name.to_string());
                            }
                        }
                    }
                }
            }
            app.manage(app_state);

            // MDL WebView extraction state
            app.manage(scraper::mydramalist::MdlExtractState(
                std::sync::Mutex::new(None),
            ));
            app.manage(scraper::mydramalist::MdlPageInfoState(
                std::sync::Mutex::new(None),
            ));

            // Google OAuth state (no hardcoded OAuth secrets)
            {
                let app_data_dir = app
                    .path()
                    .app_data_dir()
                    .unwrap_or_else(|_| std::path::PathBuf::from("."));
                let oauth_config = google_oauth::GoogleOAuthConfig::from_env();
                let oauth_transport =
                    std::sync::Arc::new(google_oauth::ReqwestGoogleHttpTransport::new());
                #[cfg(windows)]
                let cred_store: std::sync::Arc<dyn google_oauth::CredentialStore> =
                    std::sync::Arc::new(google_oauth::WindowsCredentialStore);
                #[cfg(not(windows))]
                let cred_store: std::sync::Arc<dyn google_oauth::CredentialStore> =
                    std::sync::Arc::new(google_oauth::InMemoryCredentialStore::new());
                let manager = std::sync::Arc::new(google_oauth::GoogleAuthManager::new(
                    oauth_config,
                    &app_data_dir,
                    cred_store,
                    oauth_transport.clone(),
                    None,
                ));
                app.manage(commands::asr_api_settings::GoogleAuthState {
                    manager,
                    transport: oauth_transport,
                });
            }

            // --- Splash window ---
            let handle = app.handle().clone();

            // Read splash settings from the same settings.json
            let (splash_enabled, splash_duration_ms) = {
                let dir = app
                    .path()
                    .app_config_dir()
                    .unwrap_or_else(|_| std::path::PathBuf::from("."));
                let path = dir.join("settings.json");
                let defaults = (true, 2000u64);
                if path.exists() {
                    std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                        .map(|v| {
                            (
                                v.get("splash_enabled")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(true),
                                v.get("splash_duration_ms")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(2000),
                            )
                        })
                        .unwrap_or(defaults)
                } else {
                    defaults
                }
            };

            if !splash_enabled {
                if let Some(main) = handle.get_webview_window("main") {
                    let _ = main.show();
                    let _ = main.set_focus();
                }
            } else {
                let splash_result = tauri::WebviewWindowBuilder::new(
                    &handle,
                    "splash",
                    tauri::WebviewUrl::App("splash.html".into()),
                )
                .title("")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .inner_size(800.0, 450.0)
                .center()
                .build();

                match splash_result {
                    Ok(splash) => {
                        let _ = splash.set_shadow(false);
                        let _ = splash.show();
                        let handle_for_task = handle.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(
                                splash_duration_ms,
                            ))
                            .await;

                            if let Some(splash) =
                                handle_for_task.get_webview_window("splash")
                            {
                                let _ = splash.close();
                            }
                            if let Some(main) = handle_for_task.get_webview_window("main") {
                                let _ = main.show();
                                let _ = main.set_focus();
                            }
                        });
                    }
                    Err(e) => {
                        eprintln!("[Splash] Failed to create splash window: {}", e);
                        // Fallback: show main window immediately
                        if let Some(main) = handle.get_webview_window("main") {
                            let _ = main.show();
                            let _ = main.set_focus();
                        }
                    }
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::project::create_project,
            commands::project::open_project,
            commands::project::get_project_config,
            commands::project::save_project_config,
            commands::srt::parse_srt_file,
            commands::srt::get_srt_entries,
            commands::srt::save_srt_file,
            commands::srt::list_srt_in_dir,
            commands::srt::generate_srt_synopsis,
            commands::srt::extract_srt_body_candidates,
            commands::srt::detect_srt_scenes,
            commands::srt::analyze_scene_context,
            commands::srt::save_srt_analysis,
            commands::srt::load_srt_analyses,
            commands::srt::resolve_synopsis_katakana,
            commands::srt::get_translation_readiness_for_srt,
            commands::srt::resolve_unresolved_term_ai,
            commands::srt::resolve_unresolved_term_ai_openai,
            commands::srt::resolve_unresolved_terms_batch_openai,
            commands::dictionary::load_character_dictionary,
            commands::dictionary::get_characters,
            commands::dictionary::save_character_dictionary,
            commands::dictionary::load_glossary_dictionary,
            commands::dictionary::get_glossary,
            commands::dictionary::save_glossary_dictionary,
            commands::llm::set_provider_config,
            commands::llm::get_provider_config,
            commands::llm::test_llm_connection,
            commands::llm::check_active_connection,
            commands::llm::set_active_env_var,
            commands::llm::get_active_env_var,
            commands::llm::check_env_var_key_exists,
            commands::llm::list_provider_presets,
            envstore::get_env_var,
            envstore::set_env_var,
            envstore::delete_env_var,
            envstore::list_env_vars,
            commands::translation::start_translation,
            commands::translation::cancel_translation,
            commands::scraper::scrape_url,
            commands::scraper::scrape_all,
            commands::scraper::merge_characters,
            commands::scraper::save_scrape_result,
            commands::scraper::load_scrape_result,
            commands::scraper::save_merged_characters,
            commands::scraper::load_merged_characters,
            commands::scraper::merged_to_dictionary,
            commands::scraper::save_raw_html,
            commands::scraper::parse_mdl_paste,
            commands::scraper::parse_mdl_html_paste,
            commands::scraper::parse_douban_paste,
            commands::scraper::parse_tmdb_paste,
            commands::scraper::search_tmdb,
            commands::scraper::scrape_tmdb_credits,
            commands::scraper::build_character_dict,
            commands::scraper::enrich_dict_kanji,
            commands::scraper::merge_cast_entries,
            commands::scraper::verify_character_dict,
            commands::scraper::generate_character_aliases,
            commands::scraper::search_database_url,
            commands::scraper::open_mdl_window,
            commands::scraper::receive_mdl_extract,
            commands::scraper::get_mdl_extract,
            commands::scraper::extract_mdl_data,
            commands::scraper::inspect_mdl_page,
            commands::scraper::receive_mdl_page_info,
            commands::scraper::get_mdl_page_info,
            commands::scraper::close_mdl_window,
            commands::drama_info::save_drama_info,
            commands::drama_info::load_drama_info,
            commands::service_settings::get_service_settings,
            commands::service_settings::save_service_settings,
            commands::service_settings::get_llm_task_model_settings,
            commands::service_settings::save_llm_task_model_settings,
            commands::service_settings::test_tmdb_connection,
            commands::service_settings::test_openai_ai_confirm,
            commands::service_settings::get_provider_settings,
            commands::service_settings::save_provider_settings,
            commands::util::open_url,
            commands::synopsis::summarize_synopsis,
            commands::ja_kanji::correct_ja_kanji,
            commands::srt::disambiguate_zh_context,
            commands::normalization::apply_normalization_rules_command,
            commands::normalization::load_normalization_rules,
            commands::normalization::save_normalization_rules,
            get_node_prerequisites_status,
            open_node_download_page,
            check_node_winget_status,
            run_node_winget_action,
            run_node_npm_uninstall,
            check_npm_latest_status,
            run_npm_latest_upgrade,
            get_cli_tools_status,
            get_cli_auth_status,
            check_cli_tools_latest_version,
            install_cli_tool,
            update_cli_tool,
            recover_cli_tool_state,
            launch_cli_auth,
            test_dsh_api_connection,
            save_dsh_api_key,
            get_antigravity_cli_status,
            check_antigravity_cli_latest_version,
            install_antigravity_cli,
            update_antigravity_cli,
            is_updater_configured,
            restart_app_for_update,
            mcp_api_settings::get_mcp_api_settings,
            mcp_api_settings::update_mcp_provider_settings,
            mcp_api_settings::set_mcp_provider_api_key,
            mcp_api_settings::delete_mcp_provider_api_key,
            // Ollama settings (10 commands)
            commands::ollama_settings::test_connection_ollama,
            commands::ollama_settings::ollama_runtime_get_status,
            commands::ollama_settings::ollama_runtime_start,
            commands::ollama_settings::ollama_runtime_check_update,
            commands::ollama_settings::ollama_runtime_install_or_upgrade,
            commands::ollama_settings::ollama_models_get_catalog,
            commands::ollama_settings::ollama_model_pull,
            commands::ollama_settings::ollama_model_pull_cancel,
            commands::ollama_settings::ollama_model_delete,
            commands::ollama_settings::call_ollama_chat,
            // Local ASR environment (20 commands)
            commands::local_asr::get_host_platform,
            commands::local_asr::docker_check_status,
            commands::local_asr::docker_start_desktop,
            commands::local_asr::docker_install_desktop,
            commands::local_asr::macos_install_runtime_deps,
            commands::local_asr::macos_get_runtime_tools_status,
            commands::local_asr::macos_check_runtime_tool_update,
            commands::local_asr::macos_install_or_upgrade_runtime_tool,
            commands::local_asr::hf_token_get_status,
            commands::local_asr::hf_token_save,
            commands::local_asr::hf_token_delete,
            commands::local_asr::local_asr_get_status,
            commands::local_asr::local_asr_get_status_fast,
            commands::local_asr::local_asr_get_engine_status,
            commands::local_asr::local_asr_get_compute_mode,
            commands::local_asr::local_asr_set_compute_mode,
            commands::local_asr::local_asr_install,
            commands::local_asr::local_asr_uninstall,
            commands::local_asr::local_asr_transcribe,
            commands::local_asr::cleanup_work_job,
            commands::local_asr::open_directory,
            commands::local_asr::resolve_css_cli_path,
            commands::local_asr::cancel_transcription,
            // ASR API settings (20 commands)
            commands::asr_api_settings::load_api_settings,
            commands::asr_api_settings::save_provider_config,
            commands::asr_api_settings::save_provider_secret,
            commands::asr_api_settings::save_asr_selection,
            commands::asr_api_settings::fetch_models,
            commands::asr_api_settings::google_auth_get_status,
            commands::asr_api_settings::google_auth_login,
            commands::asr_api_settings::google_auth_switch_account,
            commands::asr_api_settings::google_auth_cancel_login,
            commands::asr_api_settings::google_auth_logout,
            commands::asr_api_settings::google_auth_revoke,
            commands::asr_api_settings::google_auth_confirm_project,
            commands::asr_api_settings::google_auth_complete_onboarding,
            commands::asr_api_settings::google_stt_list_projects,
            commands::asr_api_settings::google_stt_recognize,
            commands::asr_api_settings::google_stt_run_builtin_test,
            commands::asr_api_settings::google_stt_check_speech_api_state,
            commands::asr_api_settings::google_stt_enable_speech_api,
            commands::asr_api_settings::xiaomi_mimo_asr_recognize,
            commands::asr_api_settings::xiaomi_mimo_asr_run_builtin_test,
            // Transcribe utility commands (4 commands)
            commands::transcribe::get_audio_duration_secs,
            commands::transcribe::save_text_file,
            commands::transcribe::save_transcript_document,
            commands::transcribe::load_transcript_document,
            commands::transcribe::export_transcript_bundle,
            commands::transcribe::read_context_text_file,
            commands::transcribe::list_video_files_in_dir,
            commands::pipeline::pipeline_get_language_profiles,
            commands::pipeline::pipeline_get_drama_engines,
            commands::pipeline::pipeline_check_prerequisites,
            commands::pipeline::pipeline_install_prerequisite,
            commands::pipeline::pipeline_check_prerequisite_updates,
            commands::pipeline::pipeline_update_prerequisite,
            commands::pipeline::pipeline_align_and_diarize,
            commands::pipeline::pipeline_ollama_chat,
            commands::pipeline::project_get_state,
            commands::pipeline::project_record_stage,
            commands::pipeline::project_select_active_run,
            commands::pipeline::project_save_manual_edit,
            commands::pipeline::pipeline_run_scene_correction,
            commands::pipeline::pipeline_run_scene_translation,
            commands::pipeline::pipeline_run_scene_compaction,
            commands::pipeline::pipeline_detect_changed_chunks,
            commands::pipeline::pipeline_get_shared_config_defaults,
            commands::pipeline::pipeline_apply_display_linger,
            commands::pipeline::pipeline_detect_screen_line_overflows,
            commands::pipeline::pipeline_select_realign_targets,
            commands::pipeline::pipeline_recover_unresolved_alignments,
            commands::pipeline::pipeline_filter_valid_provisional,
            commands::pipeline::pipeline_sanitize_handoff_utterances,
            commands::pipeline::pipeline_build_preview_cues,
            commands::pipeline::pipeline_render_subtitles,
            commands::pipeline::pipeline_export_handoff_bundle,
            commands::pipeline::pipeline_load_handoff_bundle,
            commands::pipeline::pipeline_list_handoff_bundles,
            commands::pipeline::pipeline_api_chat,
            commands::pipeline::pipeline_cli_chat,
            commands::pipeline::pipeline_get_default_chunking_params,
            commands::pipeline::pipeline_parse_rttm,
            commands::pipeline::pipeline_build_asr_chunks,
            commands::pipeline::pipeline_resplit_subtitles,
            commands::pipeline::pipeline_export_subtitles,
            commands::pipeline::pipeline_evaluate_diarization,
            commands::pipeline::pipeline_get_translation_presets,
            commands::pipeline::pipeline_build_correction_prompt,
            commands::pipeline::pipeline_validate_correction_output,
            commands::pipeline::pipeline_build_translation_prompt,
            commands::pipeline::pipeline_evaluate_complementarity,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[tauri::command]
async fn get_node_prerequisites_status(
    refresh: Option<bool>,
) -> Result<cli_tools::NodePrerequisiteStatus, String> {
    Ok(cli_tools::get_prerequisites_status_cached(refresh.unwrap_or(false)).await)
}

#[tauri::command]
fn open_node_download_page() -> Result<(), String> {
    cli_tools::open_node_download_page()
}

#[tauri::command]
async fn check_node_winget_status() -> Result<cli_tools::NodeWingetUpdateInfo, String> {
    Ok(cli_tools::check_node_winget_status().await)
}

#[tauri::command]
async fn run_node_winget_action(
    action: cli_tools::NodeWingetAction,
    package_id: String,
) -> Result<cli_tools::NodeWingetActionResult, String> {
    cli_tools::run_node_winget_action(action, package_id).await
}

#[tauri::command]
async fn run_node_npm_uninstall(
    options: cli_tools::NodeNpmUninstallOptions,
) -> Result<cli_tools::NodeNpmUninstallResult, String> {
    cli_tools::run_node_npm_uninstall(options).await
}

#[tauri::command]
async fn check_npm_latest_status() -> Result<cli_tools::NpmUpdateInfo, String> {
    Ok(cli_tools::check_npm_latest_status().await)
}

#[tauri::command]
async fn run_npm_latest_upgrade() -> Result<cli_tools::NpmUpgradeResult, String> {
    Ok(cli_tools::run_npm_latest_upgrade().await)
}

#[tauri::command]
async fn get_cli_tools_status(
    refresh: Option<bool>,
) -> Result<Vec<cli_tools::CliToolInfo>, String> {
    cli_tools::get_cli_tools_status_cached(refresh.unwrap_or(false)).await
}

#[tauri::command]
async fn get_cli_auth_status(refresh: Option<bool>) -> Result<Vec<cli_tools::CliAuthInfo>, String> {
    cli_tools::get_cli_auth_status_cached(refresh.unwrap_or(false)).await
}

#[tauri::command]
async fn check_cli_tools_latest_version() -> Result<Vec<cli_tools::CliToolInfo>, String> {
    cli_tools::check_cli_tools_latest_version().await
}

#[tauri::command]
async fn install_cli_tool(name: String) -> Result<cli_tools::CliToolInfo, String> {
    cli_tools::run_cli_install(&name).await
}

#[tauri::command]
async fn update_cli_tool(name: String, check_id: String) -> Result<cli_tools::CliToolInfo, String> {
    cli_tools::run_cli_update(&name, &check_id).await
}

#[tauri::command]
async fn recover_cli_tool_state(name: String) -> Result<cli_tools::CliToolInfo, String> {
    cli_tools::recover_cli_tool_state(&name).await
}

#[tauri::command]
fn launch_cli_auth(app: tauri::AppHandle, tool_name: String) -> Result<(), String> {
    let resource_dir = app.path().resource_dir().ok();
    cli_tools::launch_cli_auth_with_resource_dir(&tool_name, resource_dir.as_deref())
}

#[tauri::command]
async fn test_dsh_api_connection() -> Result<cli_tools::DshApiConnectionTestResult, String> {
    Ok(cli_tools::test_dsh_api_connection().await)
}

#[tauri::command]
async fn save_dsh_api_key(
    env_var_name: String,
    api_key: String,
) -> Result<cli_tools::DshApiKeySaveResult, String> {
    cli_tools::save_dsh_api_key(env_var_name, api_key).await
}

#[tauri::command]
async fn get_antigravity_cli_status(
    refresh: Option<bool>,
) -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    Ok(cli_tools::get_antigravity_cli_status(refresh).await)
}

#[tauri::command]
async fn check_antigravity_cli_latest_version(
) -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    Ok(cli_tools::check_antigravity_cli_latest_version().await)
}

#[tauri::command]
async fn install_antigravity_cli() -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    cli_tools::install_antigravity_cli().await
}

#[tauri::command]
async fn update_antigravity_cli() -> Result<cli_tools::AntigravityCliPreflightStatus, String> {
    cli_tools::update_antigravity_cli().await
}

#[tauri::command]
fn is_updater_configured(app_handle: tauri::AppHandle) -> bool {
    app_handle
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

#[tauri::command]
fn restart_app_for_update(app_handle: tauri::AppHandle) {
    app_handle.restart();
}
