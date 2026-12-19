use crate::{
    app_state::{AppSettings, AppState, DEFAULT_SHORTCUT},
    diagnostics,
    models::DEFAULT_MODEL,
    network, overlay, sessions,
};
use std::fs;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub fn load(data_dir: &std::path::Path) -> Result<AppSettings, String> {
    let path = data_dir.join("settings.json");
    match fs::read_to_string(path) {
        Ok(value) => serde_json::from_str(&value)
            .map_err(|error| format!("The saved settings are damaged: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(AppSettings::default()),
        Err(error) => Err(format!("Could not read settings: {error}")),
    }
}

pub fn format_shortcut_display(value: &str) -> String {
    value
        .split('+')
        .map(|part| match part {
            "ctrl" => "Ctrl".to_owned(),
            "alt" => "Alt".to_owned(),
            "shift" => "Shift".to_owned(),
            "super" => "Win".to_owned(),
            other => other.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

pub fn update_tray_tooltip(app: &AppHandle, shortcut: &str) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(&format!(
            "Gloss ({})",
            format_shortcut_display(shortcut)
        )));
    }
}

pub fn activate_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    // Parse and validate before unregistering existing shortcuts so invalid input never clears them.
    let parsed: Shortcut = shortcut
        .parse()
        .map_err(|error| format!("{shortcut} is not a valid shortcut: {error}"))?;
    app.global_shortcut()
        .unregister_all()
        .map_err(|error| format!("Could not update the shortcut: {error}"))?;
    app.global_shortcut()
        .on_shortcut(parsed, |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                overlay::handle_global_shortcut(app);
            }
        })
        .map_err(|error| format!("{shortcut} is unavailable: {error}"))?;
    update_tray_tooltip(app, shortcut);
    Ok(())
}

fn set_launch_at_startup(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|error| format!("Could not update launch at startup: {error}"))
}

#[tauri::command]
pub async fn get_settings(app: AppHandle, state: State<'_, AppState>) -> Result<AppSettings, String> {
    let app_clone = app.clone();
    let enabled = tauri::async_runtime::spawn_blocking(move || launch_at_startup_enabled(&app_clone))
        .await
        .map_err(|error| format!("Could not read launch at startup: {error}"))??;
    let mut settings = state
        .settings
        .lock()
        .map_err(|_| "The settings state is unavailable.".to_owned())?;
    settings.launch_at_startup = enabled;
    Ok(settings.clone())
}

fn launch_at_startup_enabled(app: &AppHandle) -> Result<bool, String> {
    app.autolaunch()
        .is_enabled()
        .map_err(|error| format!("Could not read launch at startup: {error}"))
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<AppSettings, String> {
    if settings.shortcut.trim().is_empty() {
        return Err("Choose at least one modifier and a key.".to_owned());
    }
    settings.model = settings.model.trim().to_owned();
    if settings.model.is_empty() {
        settings.model = DEFAULT_MODEL.to_owned();
    }
    settings.proxy_url = network::normalize_proxy_url(&settings.proxy_url)?;
    let mut old = state
        .settings
        .lock()
        .map_err(|_| "The settings state is unavailable.".to_owned())?
        .clone();
    let app_for_check = app.clone();
    old.launch_at_startup =
        tauri::async_runtime::spawn_blocking(move || launch_at_startup_enabled(&app_for_check))
            .await
            .map_err(|error| format!("Could not read launch at startup: {error}"))??;

    if settings.shortcut != old.shortcut
        && let Err(message) = activate_shortcut(&app, &settings.shortcut)
    {
        let _ = activate_shortcut(&app, &old.shortcut);
        return Err(message);
    }

    let startup_changed = settings.launch_at_startup != old.launch_at_startup;
    if startup_changed {
        let app_for_startup = app.clone();
        let next_startup = settings.launch_at_startup;
        let startup_res = tauri::async_runtime::spawn_blocking(move || {
            set_launch_at_startup(&app_for_startup, next_startup)
        })
        .await
        .map_err(|error| format!("Could not update launch at startup: {error}"))?;
        if let Err(message) = startup_res {
            if settings.shortcut != old.shortcut {
                let _ = activate_shortcut(&app, &old.shortcut);
            }
            return Err(message);
        }
    }

    let payload = serde_json::to_vec_pretty(&settings)
        .map_err(|error| format!("Could not encode settings: {error}"))?;
    let settings_path = state.data_dir()?.join("settings.json");
    let write_res =
        tauri::async_runtime::spawn_blocking(move || sessions::atomic_write(&settings_path, &payload))
            .await
            .map_err(|error| format!("Could not save settings: {error}"))?;
    if let Err(message) = write_res {
        if settings.shortcut != old.shortcut {
            let _ = activate_shortcut(&app, &old.shortcut);
        }
        if startup_changed {
            let app_for_rollback = app.clone();
            let prev_startup = old.launch_at_startup;
            let _ = tauri::async_runtime::spawn_blocking(move || {
                set_launch_at_startup(&app_for_rollback, prev_startup)
            })
            .await;
        }
        return Err(message);
    }

    if settings.proxy_url != old.proxy_url {
        state.invalidate_http_client();
        state.invalidate_model_catalog();
    }
    *state
        .settings
        .lock()
        .map_err(|_| "The settings state is unavailable.".to_owned())? = settings.clone();
    Ok(settings)
}

pub fn load_and_activate(app: &AppHandle, state: &AppState) -> String {
    let Ok(data_dir) = state.data_dir() else {
        return DEFAULT_SHORTCUT.to_owned();
    };
    let mut active = load(&data_dir).unwrap_or_default();
    if let Err(error) = activate_shortcut(app, &active.shortcut) {
        diagnostics::record(format!(
            "saved shortcut '{}' unavailable ({error}); falling back to default",
            active.shortcut
        ));
        if active.shortcut != DEFAULT_SHORTCUT && activate_shortcut(app, DEFAULT_SHORTCUT).is_ok() {
            active.shortcut = DEFAULT_SHORTCUT.to_owned();
        }
    }
    let shortcut = active.shortcut.clone();
    if let Ok(mut current) = state.settings.lock() {
        *current = active;
    }
    shortcut
}

pub fn sync_autolaunch_state(app: &AppHandle, state: &AppState) {
    if let Ok(enabled) = app.autolaunch().is_enabled()
        && let Ok(mut current) = state.settings.lock()
    {
        current.launch_at_startup = enabled;
    }
}

#[cfg(test)]
mod tests {
    use crate::app_state::AppSettings;

    #[test]
    fn legacy_settings_fields_are_ignored() {
        let settings: AppSettings = serde_json::from_str(
            r#"{"shortcut":"ctrl+alt+shift+t","saveHistory":false,"autoRunAction":"translate","theme":"system"}"#,
        )
        .unwrap();
        assert!(settings.proxy_url.is_empty());
        assert!(!settings.launch_at_startup);
        assert!(settings.copy_and_close);
        assert!(
            !serde_json::to_string(&settings)
                .unwrap()
                .contains("saveHistory")
        );
    }

    #[test]
    fn launch_at_startup_defaults_off_and_round_trips() {
        let mut settings = AppSettings::default();
        assert!(!settings.launch_at_startup);
        settings.launch_at_startup = true;

        let encoded = serde_json::to_string(&settings).unwrap();
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.launch_at_startup);
        assert!(encoded.contains(r#""launchAtStartup":true"#));
    }
}
