use objc2_app_kit::NSPasteboard;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyCommand {
    Copy,
    Paste,
    Screenshot,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    fn CGEventSourceFlagsState(state_id: i32) -> u64;
}

const COMBINED_SESSION_STATE: i32 = 0;
const FLAG_SHIFT: u64 = 0x0002_0000;
const FLAG_COMMAND: u64 = 0x0010_0000;
const KEY_V: u16 = 9;
const KEYS_3_4_5: [u16; 3] = [20, 21, 23];

pub struct KeypressSensor {
    clipboard_count: isize,
    last_paste: Option<Instant>,
    last_screenshot: Option<Instant>,
}

fn ready(last: Option<Instant>, gap_ms: u64) -> bool {
    last.is_none_or(|t| t.elapsed() > Duration::from_millis(gap_ms))
}

fn key_down(key: u16) -> bool {
    unsafe { CGEventSourceKeyState(COMBINED_SESSION_STATE, key) }
}

fn clipboard_count() -> isize {
    NSPasteboard::generalPasteboard().changeCount()
}

impl KeypressSensor {
    pub fn new() -> Self {
        Self {
            clipboard_count: clipboard_count(),
            last_paste: None,
            last_screenshot: None,
        }
    }

    /// Must be called on the main thread (NSPasteboard).
    pub fn poll(&mut self) -> Option<KeyCommand> {
        // Copy: watch the clipboard's change counter. The contents are never read.
        let count = clipboard_count();
        if count != self.clipboard_count {
            self.clipboard_count = count;
            return Some(KeyCommand::Copy);
        }

        let flags = unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) };
        if flags & FLAG_COMMAND == 0 {
            return None;
        }

        // Cmd+Shift+3/4/5
        if flags & FLAG_SHIFT != 0
            && ready(self.last_screenshot, 1000)
            && KEYS_3_4_5.into_iter().any(key_down)
        {
            self.last_screenshot = Some(Instant::now());
            return Some(KeyCommand::Screenshot);
        }

        // Cmd+V
        if ready(self.last_paste, 500) && key_down(KEY_V) {
            self.last_paste = Some(Instant::now());
            return Some(KeyCommand::Paste);
        }
        None
    }
}
