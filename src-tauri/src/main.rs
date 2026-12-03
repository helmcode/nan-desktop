// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Native host relay mode (browser extension) exits before Tauri starts.
    if let Some(code) = nan_desktop_lib::native_host_relay(std::env::args_os().nth(1)) {
        std::process::exit(code);
    }
    nan_desktop_lib::run()
}
