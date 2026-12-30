fn main() {
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR must be set");
    let config_path = std::path::Path::new(&out_dir).join("oauth_client_config.rs");
    // Generate empty OAuth client defaults (never embed real secrets in repository/builds).
    let content = "\
pub const BUNDLED_OAUTH_CLIENT_ID: &str = \"\";\n\
pub const BUNDLED_OAUTH_CLIENT_SECRET: Option<&str> = None;\n\
pub const BUNDLED_OAUTH_SECRET_MODE_STR: &str = \"none\";\n\
pub const BUNDLED_OAUTH_DEFAULT_PROJECT_ID: &str = \"\";\n";
    std::fs::write(&config_path, content).expect("failed to write oauth_client_config.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // Embed Common Controls v6 manifest into Windows test binaries so comctl32.dll
        // exports TaskDialogIndirect (prevents 0xc0000139 STATUS_ENTRYPOINT_NOT_FOUND).
        println!(
            "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
    tauri_build::build()
}
