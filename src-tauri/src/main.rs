#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod sensors;

use sensors::keypress::{KeyCommand, KeypressSensor};
use sensors::system_state::poll_system_state;
use sensors::token_stats::get_token_summary;

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{Emitter, Manager, WebviewWindow};
#[cfg(windows)]
use tauri::PhysicalPosition;

static IS_DRAGGING: AtomicBool = AtomicBool::new(false);

// --- Config loading ---

fn load_config() -> serde_json::Value {
    // Look for config next to the executable, then in the project root
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    let candidates = [
        exe_dir.as_ref().map(|d| d.join("clawd.config.json")),
        Some(std::path::PathBuf::from("clawd.config.json")),
        exe_dir
            .as_ref()
            .map(|d| d.join("..").join("clawd.config.json")),
        // macOS: Clawd.app/Contents/Resources
        exe_dir
            .as_ref()
            .map(|d| d.join("..").join("Resources").join("clawd.config.json")),
    ];

    for candidate in candidates.iter().flatten() {
        if let Ok(content) = std::fs::read_to_string(candidate) {
            if let Ok(val) = serde_json::from_str(&content) {
                return val;
            }
        }
    }

    // Fallback: embedded defaults
    serde_json::json!({
        "poll": { "systemState": 2500, "cursor": 33, "keypress": 80, "tokens": 60000 },
        "window": { "width": 220, "height": 260, "margin": 24 }
    })
}

// --- State ---

struct AppState {
    drag_offset: Mutex<Option<(f64, f64)>>,
}

// --- Cursor position ---

#[derive(Serialize, Clone)]
struct CursorPos {
    x: i32,
    y: i32,
}

#[cfg(windows)]
fn get_cursor_position() -> CursorPos {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    use windows::Win32::Foundation::POINT;

    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        CursorPos { x: pt.x, y: pt.y }
    }
}

/// Cursor in points from the top-left of the primary display, matching the
/// coordinates the web view uses.
#[cfg(target_os = "macos")]
fn get_cursor_position() -> CursorPos {
    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const std::ffi::c_void) -> *mut std::ffi::c_void;
        fn CGEventGetLocation(event: *const std::ffi::c_void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const std::ffi::c_void);
    }

    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return CursorPos { x: 0, y: 0 };
        }
        let pt = CGEventGetLocation(event);
        CFRelease(event);
        CursorPos { x: pt.x as i32, y: pt.y as i32 }
    }
}

// --- Window geometry ---
// The renderer mixes window bounds with DOM coordinates. Windows uses physical
// pixels; macOS works in points, so Retina displays need logical units.

#[cfg(windows)]
fn window_rect(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let p = window.outer_position().ok()?;
    let s = window.outer_size().ok()?;
    Some((p.x, p.y, s.width as i32, s.height as i32))
}

#[cfg(target_os = "macos")]
fn window_rect(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let scale = window.scale_factor().ok()?;
    let p = window.outer_position().ok()?.to_logical::<i32>(scale);
    let s = window.outer_size().ok()?.to_logical::<i32>(scale);
    Some((p.x, p.y, s.width, s.height))
}

fn move_window(window: &WebviewWindow, x: i32, y: i32) {
    #[cfg(windows)]
    let _ = window.set_position(PhysicalPosition::new(x, y));
    #[cfg(target_os = "macos")]
    let _ = window.set_position(tauri::LogicalPosition::new(x, y));
}

/// Runs `f` on the main thread, where AppKit has to be used, and waits for it.
#[cfg(target_os = "macos")]
fn on_main<T: Send + 'static>(
    app: &tauri::AppHandle,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .ok()?;
    rx.recv().ok()
}

// --- Tauri commands ---

#[tauri::command]
fn get_window_bounds(window: WebviewWindow) -> serde_json::Value {
    let (x, y, width, height) = window_rect(&window).unwrap_or((0, 0, 220, 260));
    serde_json::json!({ "x": x, "y": y, "width": width, "height": height })
}

#[tauri::command]
fn get_screen_bounds(window: WebviewWindow) -> serde_json::Value {
    if let Some(monitor) = window.primary_monitor().ok().flatten() {
        #[cfg(windows)]
        let size = monitor.size();
        #[cfg(target_os = "macos")]
        let size = monitor.size().to_logical::<u32>(monitor.scale_factor());
        serde_json::json!({ "width": size.width, "height": size.height })
    } else {
        serde_json::json!({ "width": 1920, "height": 1080 })
    }
}

#[tauri::command]
fn drag_start(state: tauri::State<AppState>, offset_x: f64, offset_y: f64) {
    *state.drag_offset.lock().unwrap() = Some((offset_x, offset_y));
    IS_DRAGGING.store(true, Ordering::Relaxed);
}

#[tauri::command]
fn drag_end(state: tauri::State<AppState>) {
    *state.drag_offset.lock().unwrap() = None;
    IS_DRAGGING.store(false, Ordering::Relaxed);
}

#[tauri::command]
fn drag_move(
    window: WebviewWindow,
    state: tauri::State<AppState>,
    screen_x: f64,
    screen_y: f64,
) {
    if let Some((ox, oy)) = *state.drag_offset.lock().unwrap() {
        move_window(&window, (screen_x - ox) as i32, (screen_y - oy) as i32);
    }
}

#[tauri::command]
fn walk_to(window: WebviewWindow, x: f64, y: f64) {
    move_window(&window, x as i32, y as i32);
}

#[tauri::command]
fn open_claude() {
    #[cfg(target_os = "macos")]
    std::thread::spawn(|| {
        let _ = std::process::Command::new("/usr/bin/open")
            .args(["-b", "com.anthropic.claudefordesktop"])
            .status();
    });

    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "claude:"])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn();
}

#[tauri::command]
fn set_ignore_mouse_events(window: WebviewWindow, ignore: bool) {
    if ignore {
        let _ = window.set_ignore_cursor_events(true);
    } else {
        let _ = window.set_ignore_cursor_events(false);
    }
}

// --- Main ---

fn main() {
    let config = load_config();

    let poll_cursor = config["poll"]["cursor"].as_u64().unwrap_or(33);
    let poll_system = config["poll"]["systemState"].as_u64().unwrap_or(2500);
    let poll_keypress = config["poll"]["keypress"].as_u64().unwrap_or(80);
    let poll_tokens = config["poll"]["tokens"].as_u64().unwrap_or(60000);
    let win_margin = config["window"]["margin"].as_i64().unwrap_or(24) as i32;

    tauri::Builder::default()
        .manage(AppState {
            drag_offset: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            get_window_bounds,
            get_screen_bounds,
            drag_start,
            drag_end,
            drag_move,
            walk_to,
            open_claude,
            set_ignore_mouse_events,
        ])
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();

            #[cfg(target_os = "macos")]
            {
                // No Dock icon, and never take focus from the app in use
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                sensors::system_state::watch_spotify();
            }

            // Position at bottom-right (on macOS, clear of the Dock)
            #[cfg(target_os = "macos")]
            if let Some(monitor) = window.primary_monitor().ok().flatten() {
                let scale = monitor.scale_factor();
                let area = monitor.work_area();
                let pos = area.position.to_logical::<i32>(scale);
                let size = area.size.to_logical::<i32>(scale);
                move_window(
                    &window,
                    pos.x + size.width - 220 - win_margin,
                    pos.y + size.height - 260 - win_margin,
                );
            }
            #[cfg(windows)]
            if let Some(monitor) = window.primary_monitor().ok().flatten() {
                let size = monitor.size();
                let scale = monitor.scale_factor();
                let w = (size.width as f64 / scale) as i32;
                let h = (size.height as f64 / scale) as i32;
                let _ = window.set_position(PhysicalPosition::new(
                    w - 220 - win_margin,
                    h - 260 - win_margin,
                ));
            }

            // Start click-through (Rust cursor loop toggles it)
            let _ = window.set_ignore_cursor_events(true);

            // --- Cursor tracking loop (also manages click-through) ---
            let cursor_window = window.clone();
            let handle = app.handle().clone();
            let cursor_ms = poll_cursor;
            std::thread::spawn(move || {
                let mut cursor_over = false;
                loop {
                    let pos = get_cursor_position();
                    let _ = handle.emit("cursor-pos", &pos);

                    if !IS_DRAGGING.load(Ordering::Relaxed) {
                        if let Some((x, y, w, h)) = window_rect(&cursor_window) {
                            let inside =
                                pos.x >= x && pos.x < x + w && pos.y >= y && pos.y < y + h;
                            if inside != cursor_over {
                                cursor_over = inside;
                                let _ = cursor_window.set_ignore_cursor_events(!inside);
                            }
                        }
                    }

                    std::thread::sleep(std::time::Duration::from_millis(cursor_ms));
                }
            });

            // --- System state polling loop ---
            let handle = app.handle().clone();
            let system_ms = poll_system;
            std::thread::spawn(move || {
                loop {
                    #[cfg(windows)]
                    let state = poll_system_state();
                    #[cfg(target_os = "macos")]
                    let state = poll_system_state(
                        on_main(&handle, sensors::system_state::front_app).unwrap_or_default(),
                    );
                    let _ = handle.emit("system-state", state);
                    std::thread::sleep(std::time::Duration::from_millis(system_ms));
                }
            });

            // --- Keypress polling loop ---
            let handle = app.handle().clone();
            let key_ms = poll_keypress;
            let sensor = std::sync::Arc::new(Mutex::new(KeypressSensor::new()));
            std::thread::spawn(move || {
                loop {
                    #[cfg(windows)]
                    let pressed = sensor.lock().unwrap().poll();
                    #[cfg(target_os = "macos")]
                    let pressed = {
                        let sensor = sensor.clone();
                        on_main(&handle, move || sensor.lock().unwrap().poll()).flatten()
                    };
                    if let Some(cmd) = pressed {
                        let event = match cmd {
                            KeyCommand::Copy => "clipboard-copy",
                            KeyCommand::Paste => "clipboard-paste",
                            KeyCommand::Screenshot => "screenshot-taken",
                        };
                        let _ = handle.emit(event, ());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(key_ms));
                }
            });

            // --- Token stats polling loop ---
            let handle = app.handle().clone();
            let token_ms = poll_tokens;
            std::thread::spawn(move || {
                loop {
                    let stats = get_token_summary();
                    let _ = handle.emit("token-stats", stats);
                    std::thread::sleep(std::time::Duration::from_millis(token_ms));
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error running Clawd");
}
