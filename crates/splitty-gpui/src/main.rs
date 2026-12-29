//! The native desktop app's executable.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

fn main() -> anyhow::Result<()> {
    #[cfg(not(target_os = "android"))]
    return splitty_gpui::run();
    #[cfg(target_os = "android")]
    anyhow::bail!("Android starts the app through splitty-mobile")
}
