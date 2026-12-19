mod agent;
mod app_state;
mod diagnostics;
mod models;
mod network;
mod oauth;
mod overlay;
mod profile;
mod prompts;
mod responses;
mod selection;
mod sessions;
mod settings;

use app_state::{AppState, OverlayState};
use std::time::Duration;
use tauri::{
    Emitter, Manager, State,
    tray::{MouseButton, MouseButtonState, TrayIconEvent},
};
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::Threading::CreateMutexW,
    },
    core::w,
};

#[cfg(windows)]
struct SingleInstanceGuard(HANDLE);

#[cfg(windows)]
impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        let handle = unsafe { CreateMutexW(None, false, w!("Local\\GlossDesktopSingleInstance")) }
            .ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self(handle))
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
struct SingleInstanceGuard;

#[cfg(not(windows))]
impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        Some(Self)
    }
}

#[tauri::command]
fn get_overlay_state(state: State<'_, AppState>) -> Result<OverlayState, String> {
    state.overlay_snapshot()
}

#[tauri::command]
fn expand_overlay(app: tauri::AppHandle) -> Result<(), String> {
    overlay::expand_to_card(&app)
}

#[tauri::command]
fn collapse_overlay(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    match state.overlay_snapshot()? {
        OverlayState::Ready { selection, .. } => overlay::show_toolbar(&app, selection.anchor),
        OverlayState::CaptureError { .. } => overlay::show_toolbar(&app, None),
        OverlayState::Idle => overlay::show_toolbar(&app, None),
    }
}

#[tauri::command]
fn resize_card_height(app: tauri::AppHandle, visible_height: f64) -> Result<(), String> {
    overlay::resize_card_height(&app, visible_height)
}

#[tauri::command]
fn hide_overlay(app: tauri::AppHandle) -> Result<(), String> {
    diagnostics::record("overlay hide requested by UI");
    overlay::hide(&app)
}

#[tauri::command]
fn show_settings(app: tauri::AppHandle, emit_event: Option<bool>) -> Result<(), String> {
    overlay::expand_to_card_and_show(&app)?;
    if emit_event.unwrap_or(true) {
        app.emit("show-settings", ())
            .map_err(|error| format!("Could not open Gloss settings: {error}"))?;
    }
    Ok(())
}

#[tauri::command]
fn sync_window_theme(app: tauri::AppHandle, dark: bool) -> Result<(), String> {
    overlay::set_window_dark_mode(&app, dark)
}

#[cfg(windows)]
fn main_window_hwnd(app: &tauri::AppHandle) -> isize {
    app.get_webview_window("main")
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn main_window_hwnd(_app: &tauri::AppHandle) -> isize {
    0
}

#[tauri::command]
async fn copy_text(app: tauri::AppHandle, text: String) -> Result<(), String> {
    let owner = main_window_hwnd(&app);
    tauri::async_runtime::spawn_blocking(move || selection::write_clipboard_text(&text, owner))
        .await
        .map_err(|error| format!("Could not copy text: {error}"))?
}

#[tauri::command]
async fn replace_selection(app: tauri::AppHandle, text: String) -> Result<(), String> {
    let owner = main_window_hwnd(&app);
    let target_hwnd = overlay::last_target_hwnd();
    overlay::hide(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        selection::paste_text_to_window(target_hwnd, &text, owner)
    })
    .await
    .map_err(|error| format!("Could not replace selection: {error}"))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Prevent duplicate background instances fighting over global shortcuts and tray icons.
    let Some(_single_instance) = SingleInstanceGuard::acquire() else {
        return;
    };

    let shortcut_plugin = tauri_plugin_global_shortcut::Builder::new().build();

    tauri::Builder::default()
        .manage(AppState::default())
        .plugin(shortcut_plugin)
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            overlay::init_main_thread();

            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|error| format!("Could not resolve the Gloss data directory: {error}"))?;
            std::fs::create_dir_all(&data_dir)?;
            diagnostics::init(&data_dir);
            app.state::<AppState>()
                .set_data_dir(data_dir.clone())
                .map_err(std::io::Error::other)?;
            overlay::configure_app(app.handle()).map_err(std::io::Error::other)?;
            if let Some(window) = app.get_webview_window("main") {
                let _ = overlay::configure_window(&window);
            }

            let open_item =
                tauri::menu::MenuItem::with_id(app, "open", "Open Gloss", true, None::<&str>)?;
            let settings_item =
                tauri::menu::MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
            let quit_item =
                tauri::menu::MenuItem::with_id(app, "quit", "Quit Gloss", true, None::<&str>)?;
            let tray_menu =
                tauri::menu::Menu::with_items(app, &[&open_item, &settings_item, &quit_item])?;

            let active_shortcut =
                settings::load_and_activate(app.handle(), &app.state::<AppState>());
            let tooltip = format!(
                "Gloss — {}",
                settings::format_shortcut_display(&active_shortcut)
            );
            let mut tray = tauri::tray::TrayIconBuilder::with_id("main-tray")
                .menu(&tray_menu)
                .tooltip(&tooltip);
            // A separate alpha mask lets macOS choose the menu bar foreground color.
            #[cfg(target_os = "macos")]
            {
                tray = tray
                    .icon(tauri::include_image!("icons/tray-template.png"))
                    .icon_as_template(true);
            }
            #[cfg(not(target_os = "macos"))]
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    let _ = overlay::open_quick_input(tray.app_handle());
                }
            })
            .on_menu_event(|app, event| {
                if event.id() == "open" {
                    let _ = overlay::open_quick_input(app);
                } else if event.id() == "settings" {
                    let _ = show_settings(app.clone(), Some(true));
                } else if event.id() == "quit" {
                    diagnostics::record("app quit requested from tray");
                    overlay::mark_exiting();
                    app.state::<AppState>().cancel_active_stream();
                    app.exit(0);
                }
            })
            .build(app)?;

            // Defer non-critical startup work (prompt template migration, Windows Registry
            // autostart check, and TLS root cert pre-warming) off the main UI thread so cold
            // startup finishes immediately.
            let warmup_app = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = prompts::ensure_editable_templates(&data_dir) {
                    diagnostics::record(format!("prompt template init warning: {error}"));
                }
                let state = warmup_app.state::<AppState>();
                settings::sync_autolaunch_state(&warmup_app, &state);
                let _ = network::build_client(
                    &state,
                    Duration::from_secs(10),
                    Duration::from_secs(180),
                );
            });

            // Warm the live Codex model catalog asynchronously so Settings and first-turn
            // requests immediately know the account's live models and valid reasoning efforts.
            let catalog_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = catalog_app.state::<AppState>();
                models::warm_catalog(&state).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_overlay_state,
            expand_overlay,
            collapse_overlay,
            resize_card_height,
            hide_overlay,
            show_settings,
            sync_window_theme,
            copy_text,
            replace_selection,
            oauth::start_oauth_login,
            oauth::get_auth_status,
            oauth::logout_oauth,
            agent::start_action,
            agent::submit_follow_up,
            agent::request_breakdown,
            agent::explain_selection,
            agent::mark_got_it,
            agent::retry_turn,
            agent::cancel_stream,
            agent::get_active_session,
            agent::list_history,
            agent::load_history,
            agent::delete_history,
            profile::get_learner_profile,
            models::list_models,
            settings::get_settings,
            settings::update_settings,
        ])
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if overlay::is_exiting() {
                    return;
                }
                diagnostics::record("native close requested; hiding overlay");
                api.prevent_close();
                let _ = overlay::hide(window.app_handle());
            }
            tauri::WindowEvent::Focused(true) => {
                if let Some(webview) = window.app_handle().get_webview_window("main") {
                    let _ = overlay::configure_window(&webview);
                }
            }
            _ => {}
        })
        .run(tauri::generate_context!())
        .expect("error while running Gloss");

    overlay::mark_exiting();
    diagnostics::record("app event loop exited");
}
