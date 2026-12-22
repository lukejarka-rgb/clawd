#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
    let menu = MenuBuilder::new(&window).text("quit", "Quit Clawd").build()?;
    window.popup_menu(&menu)
}

// --- Main ---

fn main() {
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

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error running Clawd");
}
