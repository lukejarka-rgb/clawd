#[cfg_attr(windows, path = "system_state_windows.rs")]
#[cfg_attr(target_os = "macos", path = "system_state_macos.rs")]
pub mod system_state;

#[cfg_attr(windows, path = "keypress_windows.rs")]
#[cfg_attr(target_os = "macos", path = "keypress_macos.rs")]
pub mod keypress;

pub mod token_stats;

/// Pure parsing helpers for the macOS sensors (testable on any platform).
#[cfg(any(target_os = "macos", test))]
pub mod macos_parse;
