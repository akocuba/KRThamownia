use hamownia_infrastructure::session_file::ApplicationInfo;

/// Filled in by the build script.
pub fn application() -> ApplicationInfo {
    ApplicationInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: option_env!("HAMOWNIA_COMMIT").map(str::to_owned),
        dirty: option_env!("HAMOWNIA_DIRTY").map(|value| value == "true"),
        profile: env!("HAMOWNIA_PROFILE").to_owned(),
    }
}
