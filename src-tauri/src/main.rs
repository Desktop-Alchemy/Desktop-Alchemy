#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    #[cfg(all(windows, debug_assertions, feature = "diagnostics"))]
    if let Some(directory) = std::env::var_os("ALCHEMY_UPDATE_TEST_FIXTURE") {
        desktop_alchemy_core::app::check_update_fixture(&std::path::PathBuf::from(directory));
    }
    if std::env::args_os().any(|a| a == "--check-installation") {
        if let Err(e) = desktop_alchemy_core::app::check_installation() {
            eprintln!("{e:#}");
            std::process::exit(1)
        }
        return;
    }
    desktop_alchemy_core::app::run()
}
