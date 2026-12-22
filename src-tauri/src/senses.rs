//! What Clawd notices on macOS: copy, paste, the battery and Apple Music.
//! Clipboard contents are never read, only the fact that they changed.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Battery {
    pub level: u32,
    pub plugged: bool,
}

/// Parses `pmset -g batt`. None on Macs without a battery.
pub fn parse_battery(out: &str) -> Option<Battery> {
    let line = out.lines().find(|l| l.contains("InternalBattery"))?;
    let level = line.split('%').next()?.split_whitespace().last()?.parse().ok()?;
    Some(Battery { level, plugged: !out.contains("'Battery Power'") })
}

/// Whether `pmset -g assertions` shows this process playing audio.
pub fn is_playing_audio(out: &str, pid: i32) -> bool {
    let created_for = format!("Created for PID: {pid}.");
    let own = format!("pid {pid}(");
    out.lines().any(|l| {
        let l = l.trim();
        l == created_for || (l.starts_with(&own) && l.to_lowercase().contains("playback"))
    })
}

#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSPasteboard, NSRunningApplication};
    use objc2_foundation::{ns_string, NSDictionary, NSString};
    use std::ffi::c_void;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

    fn pmset(what: &str) -> String {
        Command::new("/usr/bin/pmset")
            .args(["-g", what])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    // --- Battery ---

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSGetTimeRemainingEstimate() -> f64;
    }

    /// Cheap check used to spot the charger being plugged in or pulled out.
    pub fn on_wall_power() -> bool {
        const UNLIMITED: f64 = -2.0;
        unsafe { IOPSGetTimeRemainingEstimate() == UNLIMITED }
    }

    pub fn battery() -> Option<Battery> {
        parse_battery(&pmset("batt"))
    }

    // --- Copy and paste ---

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
        fn CGEventSourceFlagsState(state_id: i32) -> u64;
    }

    /// Counts up on every copy. Call on the main thread.
    pub fn clipboard_changes() -> isize {
        NSPasteboard::generalPasteboard().changeCount()
    }

    pub fn paste_keys_down() -> bool {
        const SESSION: i32 = 0;
        const COMMAND: u64 = 0x0010_0000;
        const V: u16 = 9;
        unsafe { CGEventSourceFlagsState(SESSION) & COMMAND != 0 && CGEventSourceKeyState(SESSION, V) }
    }

    // --- Apple Music: it announces play, pause and track changes ---

    static PLAYING: AtomicBool = AtomicBool::new(false);
    static TRACK: AtomicU32 = AtomicU32::new(0);

    type Callback =
        extern "C-unwind" fn(*mut c_void, *mut c_void, *const c_void, *const c_void, *const c_void);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFNotificationCenterGetDistributedCenter() -> *mut c_void;
        fn CFNotificationCenterAddObserver(
            center: *mut c_void,
            observer: *const c_void,
            callback: Callback,
            name: *const c_void,
            object: *const c_void,
            suspension_behavior: isize,
        );
    }

    extern "C-unwind" fn on_music_change(
        _center: *mut c_void,
        _observer: *mut c_void,
        _name: *const c_void,
        _object: *const c_void,
        user_info: *const c_void,
    ) {
        // CFDictionary is toll-free bridged to NSDictionary.
        let info = unsafe { user_info.cast::<NSDictionary<NSString, AnyObject>>().as_ref() };
        let Some(info) = info else { return };
        let text = |key: &NSString| {
            info.objectForKey(key)
                .and_then(|v| v.downcast::<NSString>().ok())
                .map(|s| s.to_string())
        };
        PLAYING.store(text(ns_string!("Player State")).as_deref() == Some("Playing"), Relaxed);
        // Only a fingerprint of the song is kept, to notice when it changes.
        let mut hash = DefaultHasher::new();
        (text(ns_string!("Name")), text(ns_string!("Artist")), text(ns_string!("Album"))).hash(&mut hash);
        TRACK.store(hash.finish() as u32, Relaxed);
    }

    /// Call on the main thread, whose run loop delivers the announcements.
    pub fn watch_music() {
        // Clawd is never the active app, so ask not to have them held back.
        const DELIVER_IMMEDIATELY: isize = 4;
        let name: &NSString = ns_string!("com.apple.Music.playerInfo");
        unsafe {
            CFNotificationCenterAddObserver(
                CFNotificationCenterGetDistributedCenter(),
                &raw const PLAYING as *const c_void,
                on_music_change,
                name as *const NSString as *const c_void,
                std::ptr::null(),
                DELIVER_IMMEDIATELY,
            );
        }
    }

    fn music_pid() -> Option<i32> {
        NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("com.apple.Music"))
            .iter()
            .next()
            .map(|app| app.processIdentifier())
    }

    /// Announcements only cover changes, so find out if a song is already on.
    pub fn check_music_at_launch() {
        if music_pid().is_some_and(|pid| is_playing_audio(&pmset("assertions"), pid)) {
            PLAYING.store(true, Relaxed);
        }
    }

    /// (playing, song fingerprint)
    pub fn music() -> (bool, u32) {
        if PLAYING.load(Relaxed) && music_pid().is_none() {
            PLAYING.store(false, Relaxed); // the app was quit
        }
        (PLAYING.load(Relaxed), TRACK.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery() {
        let b = |level, plugged| Some(Battery { level, plugged });
        assert_eq!(parse_battery("Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t18%; discharging; 1:02 remaining present: true\n"), b(18, false));
        assert_eq!(parse_battery("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n"), b(100, true));
        assert_eq!(parse_battery("Now drawing from 'AC Power'\n"), None);
    }

    #[test]
    fn audio_assertions() {
        let out = "   pid 189(coreaudiod): [0x1] 00:00:10 PreventUserIdleSystemSleep named: \"com.apple.audio.context\"\n\tCreated for PID: 512.\n";
        assert!(is_playing_audio(out, 512));
        assert!(!is_playing_audio(out, 51));
        assert!(is_playing_audio("  pid 77(Music): [0x2] 00:00:01 PreventUserIdleSystemSleep named: \"com.apple.Music.playback\"", 77));
        assert!(!is_playing_audio("", 77));
    }
}
