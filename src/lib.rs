pub mod core;
pub mod gui;
#[cfg(any(windows, target_os = "linux"))]
#[cfg_attr(windows, path = "tray_windows.rs")]
pub mod tray;
