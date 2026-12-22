use super::macos_parse::{parse_battery, Processes};
use chrono::Timelike;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{ns_string, NSDictionary, NSString};
use serde::Serialize;
use std::ffi::c_void;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedState {
    pub mode: String,
    pub total_instances: u32,
    pub cli_count: u32,
    pub is_desktop_running: bool,
    pub focused_process: String,
    pub spotify_playing: bool,
    pub hour: u32,
    pub battery_pct: u32,
    pub is_charging: bool,
}

const CLAUDE_DESKTOP: &str = "com.anthropic.claudefordesktop";

/// Terminals whose shells may not be child processes of the app itself
/// (session servers, tmux), so the process tree alone can miss them.
const TERMINALS: [&str; 8] = [
    "com.apple.Terminal",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "dev.warp.Warp-Stable",
    "net.kovidgoyal.kitty",
    "com.github.wez.wezterm",
    "org.alacritty",
    "co.zeit.hyper",
];

#[derive(Debug, Clone, Default)]
pub struct FrontApp {
    name: String,
    bundle_id: String,
    pid: u32,
}

/// Must be called on the main thread.
pub fn front_app() -> FrontApp {
    let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        return FrontApp::default();
    };
    FrontApp {
        name: app.localizedName().map(|s| s.to_string()).unwrap_or_default(),
        bundle_id: app.bundleIdentifier().map(|s| s.to_string()).unwrap_or_default(),
        pid: app.processIdentifier().max(0) as u32,
    }
}

// --- Spotify: it broadcasts play/pause changes, no permission required ---

static SPOTIFY_PLAYING: AtomicBool = AtomicBool::new(false);

type NotificationCallback =
    extern "C-unwind" fn(*mut c_void, *mut c_void, *const c_void, *const c_void, *const c_void);

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFNotificationCenterGetDistributedCenter() -> *mut c_void;
    fn CFNotificationCenterAddObserver(
        center: *mut c_void,
        observer: *const c_void,
        callback: NotificationCallback,
        name: *const c_void,
        object: *const c_void,
        suspension_behavior: isize,
    );
}

/// Clawd is never the active app, so ask not to have notifications held back.
const DELIVER_IMMEDIATELY: isize = 4;

extern "C-unwind" fn on_spotify_change(
    _center: *mut c_void,
    _observer: *mut c_void,
    _name: *const c_void,
    _object: *const c_void,
    user_info: *const c_void,
) {
    // CFDictionary is toll-free bridged to NSDictionary.
    let Some(info) = (unsafe { user_info.cast::<NSDictionary<NSString>>().as_ref() }) else {
        return;
    };
    let playing = info
        .objectForKey(ns_string!("Player State"))
        .and_then(|v| v.downcast::<NSString>().ok())
        .is_some_and(|s| s.to_string() == "Playing");
    SPOTIFY_PLAYING.store(playing, Ordering::Relaxed);
}

/// Must be called on the main thread, whose run loop delivers the events.
pub fn watch_spotify() {
    let name: &NSString = ns_string!("com.spotify.client.PlaybackStateChanged");
    unsafe {
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDistributedCenter(),
            &raw const SPOTIFY_PLAYING as *const c_void,
            on_spotify_change,
            name as *const NSString as *const c_void,
            std::ptr::null(),
            DELIVER_IMMEDIATELY,
        );
    }
}

fn run(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

pub fn poll_system_state(front: FrontApp) -> DerivedState {
    let procs = Processes::parse(&run("/bin/ps", &["-axww", "-o", "pid=,ppid=,args="]));
    let (battery_pct, is_charging) = parse_battery(&run("/usr/bin/pmset", &["-g", "batt"]));
    let cli_count = procs.cli_count();

    let is_desktop_focused = front.bundle_id == CLAUDE_DESKTOP;
    let is_cli_focused = cli_count > 0
        && (procs.app_hosts_cli(front.pid) || TERMINALS.contains(&front.bundle_id.as_str()));

    let mode = if is_desktop_focused || is_cli_focused {
        "action"
    } else if procs.desktop_running
        || cli_count > 0
        || front.bundle_id.is_empty()
        || front.bundle_id == "com.apple.finder"
    {
        "awake"
    } else {
        "asleep"
    };

    DerivedState {
        mode: mode.to_string(),
        total_instances: cli_count.max(1),
        cli_count,
        is_desktop_running: procs.desktop_running,
        focused_process: front.name,
        spotify_playing: procs.spotify_running && SPOTIFY_PLAYING.load(Ordering::Relaxed),
        hour: chrono::Local::now().hour(),
        battery_pct,
        is_charging,
    }
}
