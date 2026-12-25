//! Native desktop runner for `pask-gui` on macOS, Windows, and Linux.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn initial_window_size() -> (i32, i32) {
    if let Ok(raw) = std::env::var("PASK_GUI_SIZE") {
        let mut parts = raw.trim().split(['x', 'X', ',']);
        if let (Some(w), Some(h)) = (
            parts.next().and_then(|s| s.trim().parse::<i32>().ok()),
            parts.next().and_then(|s| s.trim().parse::<i32>().ok()),
        ) && w >= 320
            && h >= 480
        {
            return (w, h);
        }
    }
    if std::env::var("PASK_GUI_LAYOUT")
        .ok()
        .map(|s| s.trim().eq_ignore_ascii_case("mobile"))
        .unwrap_or(false)
    {
        return (412, 915);
    }
    (1280, 800)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    env_logger::init();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<pask_gui::App>()),
        platform::AppOptions {
            title: "pask".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "dev.sundy.pask".to_owned(),
            size: initial_window_size(),
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn main() {}
