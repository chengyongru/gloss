use crate::{
    app_state::{AppState, OverlayState},
    diagnostics,
    selection::{SelectionRect, capture_selected_text},
    sessions::infer_default_action,
};
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior};
#[cfg(windows)]
use std::mem::size_of;
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        mpsc,
    },
    thread::ThreadId,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(windows))]
use tauri::{PhysicalPosition, PhysicalSize};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Dwm::{
        DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    },
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Controls::MARGINS,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
            GetWindowThreadProcessId, HWND_TOPMOST, IsHungAppWindow, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
            SetWindowLongPtrW, SetWindowPos, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY,
            WM_NCPAINT, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
            WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
        },
    },
};

// Native Windows 11 DWM rounded corners + shadow + Transient Acrylic fill the full HWND (0 gutter).
const GUTTER_X: f64 = 0.0;
const GUTTER_TOP: f64 = 0.0;
const GUTTER_BOTTOM: f64 = 0.0;

const TOOLBAR_VISIBLE_WIDTH: f64 = 460.0;
const TOOLBAR_VISIBLE_HEIGHT: f64 = 52.0;

const CARD_VISIBLE_WIDTH: f64 = 460.0;
const CARD_MIN_VISIBLE_HEIGHT: f64 = 168.0;
const CARD_INITIAL_VISIBLE_HEIGHT: f64 = 236.0;
const CARD_DEFAULT_PANEL_HEIGHT: f64 = 490.0;
const CARD_MAX_VISIBLE_HEIGHT: f64 = 520.0;

const TOOLBAR_WIDTH: f64 = TOOLBAR_VISIBLE_WIDTH + GUTTER_X * 2.0;
const TOOLBAR_HEIGHT: f64 = TOOLBAR_VISIBLE_HEIGHT + GUTTER_TOP + GUTTER_BOTTOM;

const EDGE_GAP: f64 = 10.0;
const ANCHOR_GAP: f64 = 8.0;
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(4);

static ACTIVE_CAPTURE_ID: AtomicU64 = AtomicU64::new(0);
static NEXT_CAPTURE_ID: AtomicU64 = AtomicU64::new(1);
static MAIN_THREAD_ID: OnceLock<ThreadId> = OnceLock::new();
static APP_EXITING: AtomicBool = AtomicBool::new(false);
static CARD_IS_OPEN: AtomicBool = AtomicBool::new(false);
static LAST_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static DARK_MODE: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static SUBCLASS_INSTALLED: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
const GLOSS_SUBCLASS_ID: usize = 0x474C_5353;

pub fn init_main_thread() {
    let _ = MAIN_THREAD_ID.set(std::thread::current().id());
}

pub fn mark_exiting() {
    APP_EXITING.store(true, Ordering::Release);
}

pub fn is_exiting() -> bool {
    APP_EXITING.load(Ordering::Acquire)
}

pub fn last_target_hwnd() -> isize {
    LAST_TARGET_HWND.load(Ordering::Acquire)
}

pub fn configure_app(_app: &AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let app = _app;
        app.set_activation_policy(tauri::ActivationPolicy::Accessory)
            .map_err(|error| format!("Could not configure Gloss as a menu bar app: {error}"))?;
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| "The Gloss window is unavailable.".to_owned())?;
        window
            .set_visible_on_all_workspaces(true)
            .map_err(|error| {
                format!("Could not make Gloss available on every workspace: {error}")
            })?;
        configure_fullscreen_auxiliary(&window)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn configure_fullscreen_auxiliary(window: &tauri::WebviewWindow) -> Result<(), String> {
    let pointer = window
        .ns_window()
        .map_err(|error| format!("Could not access the Gloss window: {error}"))?;
    if pointer.is_null() {
        return Err("Could not access the Gloss window.".to_owned());
    }
    // SAFETY: Tauri owns this NSWindow for the lifetime of `window`; this is a short, non-owning
    // borrow on the setup thread. `ns_window` does not return a retained (+1) pointer.
    let native = unsafe { &*pointer.cast::<NSWindow>() };
    let mut behavior = native.collectionBehavior();
    behavior.remove(
        NSWindowCollectionBehavior::FullScreenPrimary | NSWindowCollectionBehavior::FullScreenNone,
    );
    behavior.insert(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    native.setCollectionBehavior(behavior);
    Ok(())
}

fn run_on_ui_thread<F>(app: &AppHandle, task: F) -> Result<(), String>
where
    F: FnOnce(&AppHandle) -> Result<(), String> + Send + 'static,
{
    if is_exiting() {
        return Ok(());
    }
    if MAIN_THREAD_ID
        .get()
        .is_none_or(|main_tid| *main_tid == std::thread::current().id())
    {
        return task(app);
    }
    let (tx, rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let app_for_ui = app.clone();
    app.run_on_main_thread(move || {
        let result = if is_exiting() {
            Ok(())
        } else {
            task(&app_for_ui)
        };
        let _ = tx.send(result);
    })
    .map_err(|error| format!("Could not dispatch window update: {error}"))?;
    rx.recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| Err("Window update timed out.".to_owned()))
}

struct CaptureGuard {
    id: u64,
}

impl CaptureGuard {
    fn acquire() -> Option<Self> {
        let id = NEXT_CAPTURE_ID.fetch_add(1, Ordering::Relaxed);
        ACTIVE_CAPTURE_ID
            .compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self { id })
    }

    fn release(&self) {
        let _ =
            ACTIVE_CAPTURE_ID.compare_exchange(self.id, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(windows)]
fn clipboard_owner(app: &AppHandle) -> isize {
    app.get_webview_window("main")
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn clipboard_owner(_app: &AppHandle) -> isize {
    0
}

pub fn handle_global_shortcut(app: &AppHandle) {
    let Some(capture_guard) = CaptureGuard::acquire() else {
        diagnostics::record("shortcut ignored while selection capture is already running");
        return;
    };
    diagnostics::record("shortcut received; selection capture started");

    if let Some(state) = app.try_state::<AppState>() {
        state.cancel_active_stream();
    }

    let owner = clipboard_owner(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let capture_task = tauri::async_runtime::spawn_blocking(move || {
            capture_selected_text(owner, &worker_cancelled)
        });
        let capture = tokio::time::timeout(CAPTURE_TIMEOUT, capture_task).await;
        if capture.is_err() {
            cancelled.store(true, Ordering::Release);
        }
        drop(capture_guard);

        let next = match capture {
            Ok(Ok(Ok(selection))) => {
                LAST_TARGET_HWND.store(selection.target_hwnd, Ordering::Release);
                let inferred_action = infer_default_action(
                    &selection.text,
                    selection.editability,
                    selection.source_app.as_deref(),
                );
                diagnostics::record(format!(
                    "selection capture completed chars={} anchored={} editability={:?} inferred={:?}",
                    selection.text.chars().count(),
                    selection.anchor.is_some(),
                    selection.editability,
                    inferred_action
                ));
                OverlayState::Ready {
                    selection,
                    inferred_action,
                }
            }
            Ok(Ok(Err(message))) => {
                LAST_TARGET_HWND.store(0, Ordering::Release);
                diagnostics::record(format!("selection capture failed: {message}"));
                OverlayState::CaptureError { message }
            }
            Ok(Err(error)) => {
                LAST_TARGET_HWND.store(0, Ordering::Release);
                let message = format!("Selection capture stopped unexpectedly: {error}");
                diagnostics::record(format!("selection capture task failed: {message}"));
                OverlayState::CaptureError { message }
            }
            Err(_) => {
                LAST_TARGET_HWND.store(0, Ordering::Release);
                let message = "Capture timed out — type or paste text here.".to_owned();
                diagnostics::record("selection capture timed out");
                OverlayState::CaptureError { message }
            }
        };

        if let Some(state) = app.try_state::<AppState>() {
            let _ = state.replace_overlay(next.clone());
        }
        let ready_open = match &next {
            OverlayState::Ready { selection, .. } => {
                Some((selection.anchor, estimate_initial_card_height(&selection.text)))
            }
            _ => None,
        };
        let _ = app.emit("overlay-state", &next);

        // 0-Decision Instant Open: pre-size card from source length so short translations
        // stream with zero mid-stream OS window resizes!
        let show_result = match ready_open {
            Some((anchor, initial_height)) => open_card_at_anchor(&app, anchor, initial_height),
            None => show_toolbar(&app, None),
        };
        if let Err(message) = show_result {
            diagnostics::record(format!("overlay show failed: {message}"));
        } else {
            diagnostics::record("overlay shown");
        }
    });
}

fn estimate_initial_card_height(text: &str) -> f64 {
    let chars = text.chars().count();
    let lines = text.lines().count();
    if chars <= 90 && lines <= 2 {
        220.0
    } else if chars <= 240 && lines <= 4 {
        280.0
    } else if chars <= 500 {
        350.0
    } else {
        420.0
    }
}

pub fn open_quick_input(app: &AppHandle) -> Result<(), String> {
    LAST_TARGET_HWND.store(0, Ordering::Release);
    if let Some(state) = app.try_state::<AppState>() {
        state.cancel_active_stream();
        let _ = state.replace_overlay(OverlayState::Idle);
    }
    let _ = app.emit("overlay-state", &OverlayState::Idle);
    show_toolbar(app, None)
}

pub fn show_toolbar(app: &AppHandle, anchor: Option<SelectionRect>) -> Result<(), String> {
    run_on_ui_thread(app, move |app| {
        CARD_IS_OPEN.store(false, Ordering::Release);
        show_toolbar_positioned(app, anchor)
    })
}

fn show_toolbar_positioned(app: &AppHandle, anchor: Option<SelectionRect>) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "The Gloss window is unavailable.".to_owned())?;
    let cursor = if anchor.is_none() {
        global_cursor_position(app)
    } else {
        None
    };
    let probe = anchor.map(|rect| (rect.center_x(), rect.top)).or(cursor);
    let monitor = probe
        .map(|(x, y)| window.monitor_from_point(x, y))
        .transpose()
        .map_err(|error| format!("Could not find the active display: {error}"))?
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())
        .ok_or_else(|| "Could not find an active display.".to_owned())?;
    let scale = monitor.scale_factor();
    let width = (TOOLBAR_WIDTH * scale).round() as i32;
    let height = (TOOLBAR_HEIGHT * scale).round() as i32;
    let gutter_x = GUTTER_X * scale;
    let gutter_top = GUTTER_TOP * scale;
    let visible_width = TOOLBAR_VISIBLE_WIDTH * scale;
    let visible_height = TOOLBAR_VISIBLE_HEIGHT * scale;

    let work = monitor.work_area();
    let gap = ANCHOR_GAP * scale;
    let edge = EDGE_GAP * scale;
    let monitor_center = (
        work.position.x as f64 + work.size.width as f64 / 2.0,
        work.position.y as f64 + work.size.height as f64 / 2.0,
    );
    let fallback = cursor.unwrap_or(monitor_center);

    let anchor_center_x = anchor.map_or(fallback.0, SelectionRect::center_x);
    let anchor_top = anchor.map_or(fallback.1, |rect| rect.top);
    let anchor_bottom = anchor.map_or(fallback.1, SelectionRect::bottom);

    let min_vis_x = work.position.x as f64 + edge;
    let max_vis_x = (work.position.x + work.size.width as i32) as f64 - visible_width - edge;
    let min_vis_y = work.position.y as f64 + edge;
    let max_vis_y = (work.position.y + work.size.height as i32) as f64 - visible_height - edge;

    let vis_x = (anchor_center_x - visible_width / 2.0).clamp(min_vis_x, max_vis_x.max(min_vis_x));
    let above_vis_y = anchor_top - visible_height - gap;
    let vis_y = if above_vis_y >= min_vis_y {
        above_vis_y
    } else {
        (anchor_bottom + gap).clamp(min_vis_y, max_vis_y.max(min_vis_y))
    };

    let x = (vis_x - gutter_x).round() as i32;
    let y = (vis_y - gutter_top).round() as i32;

    configure_window(&window)?;
    set_window_bounds_atomic(&window, x, y, width, height)?;

    if let Ok(actual_scale) = window.scale_factor()
        && (actual_scale - scale).abs() > 0.01
    {
        let w2 = (TOOLBAR_WIDTH * actual_scale).round() as i32;
        let h2 = (TOOLBAR_HEIGHT * actual_scale).round() as i32;
        set_window_bounds_atomic(&window, x, y, w2, h2)?;
    }

    #[cfg(target_os = "macos")]
    app.show()
        .map_err(|error| format!("Could not show the Gloss application: {error}"))?;
    window
        .show()
        .map_err(|error| format!("Could not show Gloss: {error}"))?;
    configure_window(&window)?;
    force_focus_window(&window);
    Ok(())
}

pub fn open_card_at_anchor(
    app: &AppHandle,
    anchor: Option<SelectionRect>,
    initial_visible_height: f64,
) -> Result<(), String> {
    run_on_ui_thread(app, move |app| {
        CARD_IS_OPEN.store(true, Ordering::Release);
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| "The Gloss window is unavailable.".to_owned())?;
        let cursor = if anchor.is_none() {
            global_cursor_position(app)
        } else {
            None
        };
        let probe = anchor.map(|rect| (rect.center_x(), rect.bottom())).or(cursor);
        let monitor = probe
            .map(|(x, y)| window.monitor_from_point(x, y))
            .transpose()
            .map_err(|error| format!("Could not find the active display: {error}"))?
            .flatten()
            .or_else(|| window.primary_monitor().ok().flatten())
            .ok_or_else(|| "Could not find an active display.".to_owned())?;

        let scale = monitor.scale_factor();
        let work = monitor.work_area();
        let edge = EDGE_GAP * scale;
        let gap = ANCHOR_GAP * scale;
        let gutter_x = GUTTER_X * scale;
        let gutter_top = GUTTER_TOP * scale;
        let gutter_bottom = GUTTER_BOTTOM * scale;

        let clamped_vis_h =
            initial_visible_height.clamp(CARD_MIN_VISIBLE_HEIGHT, CARD_MAX_VISIBLE_HEIGHT);
        let max_vis_w = (work.size.width as f64 - edge * 2.0).max(320.0);
        let max_vis_h = (work.size.height as f64 - edge * 2.0).max(200.0);
        let vis_w = (CARD_VISIBLE_WIDTH * scale).min(max_vis_w);
        let vis_h = (clamped_vis_h * scale).min(max_vis_h);

        let monitor_center = (
            work.position.x as f64 + work.size.width as f64 / 2.0,
            work.position.y as f64 + work.size.height as f64 / 2.0,
        );
        let fallback = cursor.unwrap_or(monitor_center);
        let anchor_cx = anchor.map_or(fallback.0, SelectionRect::center_x);
        let anchor_top = anchor.map_or(fallback.1, |r| r.top);
        let anchor_bottom = anchor.map_or(fallback.1, SelectionRect::bottom);

        let min_vis_x = work.position.x as f64 + edge;
        let max_vis_x = work.position.x as f64 + work.size.width as f64 - vis_w - edge;
        let min_vis_y = work.position.y as f64 + edge;
        let max_vis_y = work.position.y as f64 + work.size.height as f64 - vis_h - edge;

        let vis_x = (anchor_cx - vis_w / 2.0).clamp(min_vis_x, max_vis_x.max(min_vis_x));
        // Prefer below the selection so reading flows downward cleanly; flip above if near bottom.
        let below_y = anchor_bottom + gap;
        let vis_y = if below_y <= max_vis_y {
            below_y.max(min_vis_y)
        } else {
            (anchor_top - vis_h - gap).clamp(min_vis_y, max_vis_y.max(min_vis_y))
        };

        let x = (vis_x - gutter_x).round() as i32;
        let y = (vis_y - gutter_top).round() as i32;
        let w = (vis_w + gutter_x * 2.0).round() as i32;
        let h = (vis_h + gutter_top + gutter_bottom).round() as i32;

        configure_window(&window)?;
        set_window_bounds_atomic(&window, x, y, w, h)?;

        if let Ok(actual_scale) = window.scale_factor()
            && (actual_scale - scale).abs() > 0.01
        {
            let w2 = ((CARD_VISIBLE_WIDTH + GUTTER_X * 2.0) * actual_scale).round() as i32;
            let h2 = ((clamped_vis_h + GUTTER_TOP + GUTTER_BOTTOM) * actual_scale).round() as i32;
            set_window_bounds_atomic(&window, x, y, w2, h2)?;
        }

        #[cfg(target_os = "macos")]
        app.show()
            .map_err(|error| format!("Could not show the Gloss application: {error}"))?;
        window
            .show()
            .map_err(|error| format!("Could not show Gloss: {error}"))?;
        configure_window(&window)?;
        force_focus_window(&window);
        Ok(())
    })
}

/// Ensures the card is open (expands from toolbar if coming from Quick Input; keeps current size if already open).
pub fn ensure_card_open(app: &AppHandle) -> Result<(), String> {
    if CARD_IS_OPEN.load(Ordering::Acquire) {
        return Ok(());
    }
    run_on_ui_thread(app, |app| {
        CARD_IS_OPEN.store(true, Ordering::Release);
        expand_to_card_inner(app, CARD_INITIAL_VISIBLE_HEIGHT, false)
    })
}

pub fn expand_to_card(app: &AppHandle) -> Result<(), String> {
    run_on_ui_thread(app, |app| {
        CARD_IS_OPEN.store(true, Ordering::Release);
        expand_to_card_inner(app, CARD_DEFAULT_PANEL_HEIGHT, false)
    })
}

pub fn expand_to_card_and_show(app: &AppHandle) -> Result<(), String> {
    run_on_ui_thread(app, |app| {
        CARD_IS_OPEN.store(true, Ordering::Release);
        expand_to_card_inner(app, CARD_DEFAULT_PANEL_HEIGHT, true)
    })
}

/// Smoothly adapts the visible Card height to match its content within [168px, 520px].
pub fn resize_card_height(app: &AppHandle, visible_height: f64) -> Result<(), String> {
    if !CARD_IS_OPEN.load(Ordering::Acquire) {
        return Ok(());
    }
    let target_vis_h = visible_height.clamp(CARD_MIN_VISIBLE_HEIGHT, CARD_MAX_VISIBLE_HEIGHT);
    run_on_ui_thread(app, move |app| {
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| "The Gloss window is unavailable.".to_owned())?;
        if !window.is_visible().unwrap_or(false) {
            return Ok(());
        }
        let pos = window
            .outer_position()
            .map_err(|error| format!("Could not read position: {error}"))?;
        let size = window
            .outer_size()
            .map_err(|error| format!("Could not read size: {error}"))?;
        let monitor = window
            .current_monitor()
            .map_err(|error| format!("Could not read monitor: {error}"))?
            .or_else(|| window.primary_monitor().ok().flatten())
            .ok_or_else(|| "Could not find an active display.".to_owned())?;
        let scale = monitor.scale_factor();
        let work = monitor.work_area();
        let edge = (EDGE_GAP * scale).round() as i32;
        let gutter_top = (GUTTER_TOP * scale).round() as i32;
        let gutter_bottom = (GUTTER_BOTTOM * scale).round() as i32;

        let max_vis_h = (work.size.height as i32 - edge * 2).max(200);
        let vis_h = ((target_vis_h * scale).round() as i32).min(max_vis_h);
        let next_h = vis_h + gutter_top + gutter_bottom;

        // Avoid micro-jitter resizes (< 10 physical px difference).
        if (size.height as i32 - next_h).abs() < 10 {
            return Ok(());
        }

        let min_vis_y = work.position.y + edge;
        let max_vis_y = work.position.y + work.size.height as i32 - vis_h - edge;
        let cur_vis_y = pos.y + gutter_top;
        let clamped_vis_y = cur_vis_y.clamp(min_vis_y, max_vis_y.max(min_vis_y));
        let next_y = clamped_vis_y - gutter_top;

        set_window_bounds_atomic(&window, pos.x, next_y, size.width as i32, next_h)
    })
}

fn expand_to_card_inner(
    app: &AppHandle,
    desired_visible_height: f64,
    show_and_focus: bool,
) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "The Gloss window is unavailable.".to_owned())?;
    let is_visible = window.is_visible().unwrap_or(false);

    let (old_position, old_size, monitor) = if is_visible {
        let pos = window
            .outer_position()
            .map_err(|error| format!("Could not read the Gloss position: {error}"))?;
        let size = window
            .outer_size()
            .map_err(|error| format!("Could not read the Gloss size: {error}"))?;
        let mon = window
            .current_monitor()
            .map_err(|error| format!("Could not find the active display: {error}"))?
            .or_else(|| window.primary_monitor().ok().flatten())
            .ok_or_else(|| "Could not find an active display.".to_owned())?;
        (Some(pos), Some(size), mon)
    } else {
        let cursor = global_cursor_position(app);
        let mon = cursor
            .and_then(|(x, y)| window.monitor_from_point(x, y).ok().flatten())
            .or_else(|| window.primary_monitor().ok().flatten())
            .ok_or_else(|| "Could not find an active display.".to_owned())?;
        (None, None, mon)
    };

    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let edge = (EDGE_GAP * scale).round() as i32;
    let gutter_x = (GUTTER_X * scale).round() as i32;
    let gutter_top = (GUTTER_TOP * scale).round() as i32;
    let gutter_bottom = (GUTTER_BOTTOM * scale).round() as i32;

    let max_vis_width = work.size.width as i32 - edge * 2;
    let max_vis_height = work.size.height as i32 - edge * 2;
    let vis_width = ((CARD_VISIBLE_WIDTH * scale).round() as i32).min(max_vis_width.max(320));
    let vis_height = ((desired_visible_height * scale).round() as i32).min(max_vis_height.max(200));
    let width = vis_width + gutter_x * 2;
    let height = vis_height + gutter_top + gutter_bottom;

    let (desired_vis_x, desired_vis_y) = match (old_position, old_size) {
        (Some(pos), Some(size)) => {
            let center_x = pos.x + size.width as i32 / 2;
            (center_x - vis_width / 2, pos.y + gutter_top)
        }
        _ => (
            work.position.x + (work.size.width as i32 - vis_width) / 2,
            work.position.y + (work.size.height as i32 - vis_height) / 2,
        ),
    };

    let min_vis_x = work.position.x + edge;
    let max_vis_x = work.position.x + work.size.width as i32 - vis_width - edge;
    let min_vis_y = work.position.y + edge;
    let max_vis_y = work.position.y + work.size.height as i32 - vis_height - edge;

    let vis_x = desired_vis_x.clamp(min_vis_x, max_vis_x.max(min_vis_x));
    let vis_y = desired_vis_y.clamp(min_vis_y, max_vis_y.max(min_vis_y));
    let x = vis_x - gutter_x;
    let y = vis_y - gutter_top;

    configure_window(&window)?;
    set_window_bounds_atomic(&window, x, y, width, height)?;

    if show_and_focus {
        #[cfg(target_os = "macos")]
        app.show()
            .map_err(|error| format!("Could not show the Gloss application: {error}"))?;
        window
            .show()
            .map_err(|error| format!("Could not show Gloss: {error}"))?;
        configure_window(&window)?;
        force_focus_window(&window);
    }
    Ok(())
}

pub fn hide(app: &AppHandle) -> Result<(), String> {
    CARD_IS_OPEN.store(false, Ordering::Release);
    if let Some(state) = app.try_state::<AppState>() {
        state.cancel_active_stream();
    }
    run_on_ui_thread(app, |app| {
        app.get_webview_window("main")
            .ok_or_else(|| "The Gloss window is unavailable.".to_owned())?
            .hide()
            .map_err(|error| format!("Could not hide Gloss: {error}"))?;
        #[cfg(target_os = "macos")]
        app.hide()
            .map_err(|error| format!("Could not hide the Gloss application: {error}"))?;
        Ok(())
    })
}

pub fn set_window_dark_mode(app: &AppHandle, dark: bool) -> Result<(), String> {
    DARK_MODE.store(dark, Ordering::Release);
    run_on_ui_thread(app, move |app| {
        let Some(window) = app.get_webview_window("main") else {
            return Ok(());
        };
        apply_dark_mode_attribute(&window, dark);
        Ok(())
    })
}

#[cfg(windows)]
fn apply_dark_mode_attribute(window: &tauri::WebviewWindow, dark: bool) {
    if let Ok(native) = window.hwnd() {
        let hwnd = HWND(native.0);
        let value: i32 = if dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&value).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(not(windows))]
fn apply_dark_mode_attribute(_window: &tauri::WebviewWindow, _dark: bool) {}

/// Win32 subclass installed on the Gloss HWND to suppress Windows/DWM non-client chrome painting
/// on focus transitions (specifically `WM_NCACTIVATE(FALSE, 0)`, where `DefWindowProcW` otherwise
/// paints a white inactive titlebar strip with `"Gloss"` over the top of a frameless glass window).
#[cfg(windows)]
unsafe extern "system" fn gloss_window_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        // Passing LPARAM(-1) tells DefWindowProcW not to repaint any non-client caption strip
        // while still letting tao observe WM_NCACTIVATE and emit WindowEvent::Focused(bool).
        WM_NCACTIVATE => unsafe { DefSubclassProc(hwnd, msg, wparam, LPARAM(-1)) },
        WM_NCPAINT => LRESULT(0),
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        WM_NCDESTROY => {
            SUBCLASS_INSTALLED.store(false, Ordering::Release);
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(gloss_window_subclass_proc), uid_subclass)
            };
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(windows)]
fn ensure_window_subclass(hwnd: HWND) {
    if !SUBCLASS_INSTALLED.swap(true, Ordering::AcqRel) {
        let installed = unsafe {
            SetWindowSubclass(hwnd, Some(gloss_window_subclass_proc), GLOSS_SUBCLASS_ID, 0)
        };
        if !installed.as_bool() {
            SUBCLASS_INSTALLED.store(false, Ordering::Release);
        }
    }
}

/// Enforces bare zero-chrome Win32 styles (`WS_CLIPSIBLINGS` without `WS_CAPTION`, `WS_SYSMENU`,
/// `WS_MINIMIZEBOX`, `WS_MAXIMIZEBOX`, `WS_THICKFRAME`, or `WS_POPUP`) + `WS_EX_TOOLWINDOW` +
/// Windows 11 DWM Transient Acrylic + native rounded corners.
///
/// MUST be called AFTER `window.show()` because `tao`'s `WindowFlags::apply_diff` overwrites
/// `GWL_STYLE` and `GWL_EXSTYLE` back to `WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX`
/// whenever visibility transitions from hidden -> visible!
#[cfg(windows)]
pub fn configure_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let native = window
        .hwnd()
        .map_err(|error| format!("Could not access the Gloss window: {error}"))?;
    let hwnd = HWND(native.0);
    ensure_window_subclass(hwnd);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let chrome_bits = WS_CAPTION.0
            | WS_THICKFRAME.0
            | WS_SYSMENU.0
            | WS_MINIMIZEBOX.0
            | WS_MAXIMIZEBOX.0
            | WS_POPUP.0;
        let clean_style = style & !chrome_bits;
        if clean_style != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, clean_style as i32 as isize);
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let tool_style = (ex_style & !(WS_EX_APPWINDOW.0 as isize)) | WS_EX_TOOLWINDOW.0 as isize;
        if tool_style != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, tool_style);
        }

        // Extend DWM glass sheet edge-to-edge (100% clean with bare non-caption/non-popup style).
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        // Native Windows 11 anti-aliased rounded corners & floating DWM shadow.
        let preference: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&preference).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );

        let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&backdrop).cast(),
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        );

        // Always flush frame change so Windows 11 DWM drops any cached caption chrome immediately.
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    apply_dark_mode_attribute(window, DARK_MODE.load(Ordering::Acquire));
    Ok(())
}

#[cfg(not(windows))]
pub fn configure_window(_window: &tauri::WebviewWindow) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn set_window_bounds_atomic(
    window: &tauri::WebviewWindow,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    let native = window
        .hwnd()
        .map_err(|error| format!("Could not access the Gloss window: {error}"))?;
    let hwnd = HWND(native.0);
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            width.max(1),
            height.max(1),
            SWP_NOACTIVATE,
        )
    }
    .map_err(|error| format!("Could not position the Gloss window: {error}"))
}

#[cfg(not(windows))]
fn set_window_bounds_atomic(
    window: &tauri::WebviewWindow,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    window
        .set_size(PhysicalSize::new(width.max(1) as u32, height.max(1) as u32))
        .and_then(|_| window.set_position(PhysicalPosition::new(x, y)))
        .map_err(|error| format!("Could not position the Gloss window: {error}"))
}

#[cfg(windows)]
fn force_focus_window(window: &tauri::WebviewWindow) {
    if let Ok(native) = window.hwnd() {
        let hwnd = HWND(native.0);
        unsafe {
            let fg = GetForegroundWindow();
            let fg_can_attach = !fg.0.is_null() && !IsHungAppWindow(fg).as_bool();
            let fg_thread = if fg_can_attach {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let our_thread = GetCurrentThreadId();
            let attached = fg_thread != 0
                && fg_thread != our_thread
                && AttachThreadInput(fg_thread, our_thread, true).as_bool();
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(fg_thread, our_thread, false);
            }
        }
    }
    let _ = window.set_focus();
}

#[cfg(not(windows))]
fn force_focus_window(window: &tauri::WebviewWindow) {
    let _ = window.set_focus();
}

#[cfg(windows)]
fn global_cursor_position(_app: &AppHandle) -> Option<(f64, f64)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((f64::from(point.x), f64::from(point.y)))
}

#[cfg(not(windows))]
fn global_cursor_position(app: &AppHandle) -> Option<(f64, f64)> {
    let point = app.cursor_position().ok()?;
    Some((point.x, point.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_guard_rejects_overlapping_capture() {
        let first = CaptureGuard::acquire().expect("first capture should acquire the guard");
        assert!(CaptureGuard::acquire().is_none());
        drop(first);
        assert!(CaptureGuard::acquire().is_some());
    }
}
