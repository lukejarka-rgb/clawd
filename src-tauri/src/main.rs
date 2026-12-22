#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(any(target_os = "macos", test))]
mod perch;
#[cfg(any(target_os = "macos", test))]
mod senses;
#[cfg(any(target_os = "macos", test))]
mod updater;

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::menu::MenuBuilder;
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
        "poll": { "cursor": 33 },
        "window": { "scale": 0.5, "margin": 24 }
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

fn work_area(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let area = monitor.work_area();
    #[cfg(windows)]
    return Some((
        area.position.x,
        area.position.y,
        area.size.width as i32,
        area.size.height as i32,
    ));
    #[cfg(target_os = "macos")]
    {
        let p = area.position.to_logical::<i32>(monitor.scale_factor());
        let s = area.size.to_logical::<i32>(monitor.scale_factor());
        Some((p.x, p.y, s.width, s.height))
    }
}

/// Keep Clawd on the desktop itself: on every Space, and staying put when
/// other windows are swept aside to show the desktop.
#[cfg(target_os = "macos")]
fn pin_to_desktop(window: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior as Behavior};
    if let Ok(ptr) = window.ns_window() {
        let ns_window = unsafe { &*ptr.cast::<NSWindow>() };
        ns_window.setCollectionBehavior(
            Behavior::CanJoinAllSpaces | Behavior::Stationary | Behavior::IgnoresCycle,
        );
    }
}

fn move_window(window: &WebviewWindow, x: i32, y: i32) {
    #[cfg(windows)]
    let _ = window.set_position(PhysicalPosition::new(x, y));
    #[cfg(target_os = "macos")]
    let _ = window.set_position(tauri::LogicalPosition::new(x, y));
}

// --- Tauri commands ---

#[tauri::command]
fn get_window_bounds(window: WebviewWindow) -> serde_json::Value {
    let (x, y, width, height) = window_rect(&window).unwrap_or((0, 0, 220, 260));
    serde_json::json!({ "x": x, "y": y, "width": width, "height": height })
}

/// The part of the current display not covered by the menu bar or Dock/taskbar.
#[tauri::command]
fn get_roam_area(window: WebviewWindow) -> serde_json::Value {
    let (x, y, width, height) = work_area(&window).unwrap_or((0, 0, 1280, 720));
    serde_json::json!({ "x": x, "y": y, "width": width, "height": height })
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
fn show_menu(window: WebviewWindow) -> tauri::Result<()> {
    let menu = MenuBuilder::new(&window);
    #[cfg(target_os = "macos")]
    let menu = menu.text("update", concat!("Check for Updates (", env!("CARGO_PKG_VERSION"), ")"));
    let menu = menu.text("quit", "Quit Clawd").build()?;
    window.popup_menu(&menu)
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

/// Emits "copy" and "paste" as they happen.
#[cfg(target_os = "macos")]
fn watch_clipboard(handle: tauri::AppHandle) {
    let mut changes = on_main(&handle, senses::clipboard_changes);
    let mut pasting = false;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(50));
        let now = on_main(&handle, senses::clipboard_changes);
        if now != changes {
            changes = now;
            let _ = handle.emit("copy", ());
        }
        let down = senses::paste_keys_down();
        if down && !pasting {
            let _ = handle.emit("paste", ());
        }
        pasting = down;
    }
}

/// Emits "mood" (battery and music) on every change, and now and then anyway
/// in case the page was not listening yet.
#[cfg(target_os = "macos")]
fn watch_mood(handle: tauri::AppHandle) {
    use std::time::{Duration, Instant};

    senses::check_music_at_launch();
    let mut power = senses::on_wall_power();
    let mut battery = senses::battery();
    let mut battery_at = Instant::now();
    let mut sent = None;
    let mut sent_at = Instant::now();
    loop {
        let power_now = senses::on_wall_power();
        if power_now != power || battery_at.elapsed() > Duration::from_secs(30) {
            power = power_now;
            battery = senses::battery();
            battery_at = Instant::now();
        }
        let (playing, track) = on_main(&handle, senses::music).unwrap_or_default();
        let mood = serde_json::json!({ "battery": battery, "playing": playing, "track": track });
        if sent.as_ref() != Some(&mood) || sent_at.elapsed() > Duration::from_secs(5) {
            let _ = handle.emit("mood", &mood);
            sent = Some(mood);
            sent_at = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// Emits "perch" whenever the ledge Clawd should be on appears, moves or goes.
#[cfg(target_os = "macos")]
fn follow_front_window(handle: tauri::AppHandle, window: WebviewWindow, clawd_height: f64) {
    use std::time::{Duration, Instant};

    let mut areas: Vec<perch::Rect> = Vec::new();
    let mut areas_at: Option<Instant> = None;
    let mut current: Option<perch::Perch> = None;
    let mut candidate: (Option<i64>, Instant) = (None, Instant::now());
    let mut last_change = Instant::now();
    let mut last_sent: Option<Instant> = None;

    loop {
        if areas_at.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            areas_at = Some(Instant::now());
            areas = window
                .available_monitors()
                .unwrap_or_default()
                .iter()
                .map(|m| {
                    let area = m.work_area();
                    let p = area.position.to_logical::<f64>(m.scale_factor());
                    let s = area.size.to_logical::<f64>(m.scale_factor());
                    perch::Rect { x: p.x, y: p.y, w: s.width, h: s.height }
                })
                .collect();
        }

        let found = perch::find_perch(&perch::app_windows(), &areas, clawd_height);
        let id = found.as_ref().map(|p| p.id);
        if id != candidate.0 {
            candidate = (id, Instant::now());
        }
        // A different window has to stay in front briefly before he moves to it.
        let settled = id == current.as_ref().map(|p| p.id)
            || candidate.1.elapsed() > Duration::from_millis(350);
        let changed = settled && found != current;
        if changed {
            current = found;
            last_change = Instant::now();
        }
        // Repeat now and then in case the page was not listening yet.
        if changed || last_sent.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            last_sent = Some(Instant::now());
            let _ = handle.emit("perch", &current);
        }

        // Track closely while a window is being moved, otherwise check lazily.
        let moving = last_change.elapsed() < Duration::from_secs(1);
        std::thread::sleep(Duration::from_millis(if moving { 25 } else { 120 }));
    }
}

// --- Main ---

fn main() {
    #[cfg(target_os = "macos")]
    if updater::hand_over() {
        return;
    }

    let config = load_config();

    let poll_cursor = config["poll"]["cursor"].as_u64().unwrap_or(33);
    let scale = config["window"]["scale"].as_f64().unwrap_or(0.5).clamp(0.2, 2.0);
    let win_margin = config["window"]["margin"].as_i64().unwrap_or(24) as i32;

    tauri::Builder::default()
        .manage(AppState {
            drag_offset: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            get_window_bounds,
            get_roam_area,
            drag_start,
            drag_end,
            drag_move,
            walk_to,
            show_menu,
        ])
        .on_menu_event(|app, event| {
            #[cfg(target_os = "macos")]
            if event.id() == "update" {
                updater::check_now();
            }
            if event.id() == "quit" {
                app.exit(0);
            }
        })
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();

            #[cfg(target_os = "macos")]
            {
                // No Dock icon, and never take focus from the app in use
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                pin_to_desktop(&window);
                senses::watch_music();
            }

            let (w, h) = ((220.0 * scale).round(), (260.0 * scale).round());
            let _ = window.set_size(tauri::LogicalSize::new(w, h));

            // Start at the bottom-right, clear of the Dock/taskbar
            if let Some((x, y, width, height)) = work_area(&window) {
                #[cfg(windows)]
                let dpi = window.scale_factor().unwrap_or(1.0);
                #[cfg(target_os = "macos")]
                let dpi = 1.0;
                move_window(
                    &window,
                    x + width - (w * dpi) as i32 - win_margin,
                    y + height - (h * dpi) as i32 - win_margin,
                );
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
                            // Only his body takes clicks, not the empty space around him
                            let inside = pos.x >= x + w * 15 / 100
                                && pos.x < x + w * 85 / 100
                                && pos.y >= y + h * 58 / 100
                                && pos.y < y + h * 95 / 100;
                            if inside != cursor_over {
                                cursor_over = inside;
                                let _ = cursor_window.set_ignore_cursor_events(!inside);
                            }
                        }
                    }

                    std::thread::sleep(std::time::Duration::from_millis(cursor_ms));
                }
            });

            // --- Follow the front app window, so Clawd can stand on it ---
            #[cfg(target_os = "macos")]
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || follow_front_window(handle, window, 72.0 * scale));
                let handle = app.handle().clone();
                std::thread::spawn(move || watch_clipboard(handle));
                let handle = app.handle().clone();
                std::thread::spawn(move || watch_mood(handle));
                if let Some(url) = config["update"]["url"].as_str().filter(|u| !u.is_empty()) {
                    let (handle, url) = (app.handle().clone(), url.to_string());
                    std::thread::spawn(move || updater::run(handle, url));
                }
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error running Clawd");
}
