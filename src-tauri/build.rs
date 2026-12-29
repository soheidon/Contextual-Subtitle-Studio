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
    tauri_build::build()
}
