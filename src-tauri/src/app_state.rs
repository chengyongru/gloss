use crate::models::{CachedModelCatalog, DEFAULT_MODEL};
use crate::selection::SelectionCapture;
use crate::sessions::{ConversationSession, SessionAction};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, sync::Mutex};
use tokio::task::AbortHandle;

pub const DEFAULT_SHORTCUT: &str = "ctrl+alt+shift+t";

fn default_true() -> bool {
    true
}

fn default_model() -> String {
    DEFAULT_MODEL.to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub shortcut: String,
    pub theme: ThemePreference,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default = "default_true")]
    pub copy_and_close: bool,
    #[serde(default = "default_model")]
    pub model: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            shortcut: DEFAULT_SHORTCUT.to_owned(),
            theme: ThemePreference::System,
            proxy_url: String::new(),
            launch_at_startup: false,
            copy_and_close: true,
            model: default_model(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OverlayState {
    #[default]
    Idle,
    Ready {
        selection: SelectionCapture,
        #[serde(rename = "inferredAction")]
        inferred_action: SessionAction,
    },
    CaptureError {
        message: String,
    },
}

pub struct AppState {
    pub overlay: Mutex<OverlayState>,
    pub settings: Mutex<AppSettings>,
    pub data_dir: Mutex<Option<PathBuf>>,
    pub sessions: tokio::sync::Mutex<HashMap<String, ConversationSession>>,
    pub active_session_id: Mutex<Option<String>>,
    pub active_stream: Mutex<Option<(String, String, AbortHandle)>>,
    pub active_oauth: Mutex<Option<AbortHandle>>,
    pub http_client: Mutex<Option<(String, Client)>>,
    pub model_catalog: Mutex<Option<CachedModelCatalog>>,
    pub auth_lock: tokio::sync::Mutex<()>,
    pub profile_lock: tokio::sync::Mutex<()>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            overlay: Mutex::new(OverlayState::default()),
            settings: Mutex::new(AppSettings::default()),
            data_dir: Mutex::new(None),
            sessions: tokio::sync::Mutex::new(HashMap::new()),
            active_session_id: Mutex::new(None),
            active_stream: Mutex::new(None),
            active_oauth: Mutex::new(None),
            http_client: Mutex::new(None),
            model_catalog: Mutex::new(None),
            auth_lock: tokio::sync::Mutex::new(()),
            profile_lock: tokio::sync::Mutex::new(()),
        }
    }
}

impl AppState {
    pub fn overlay_snapshot(&self) -> Result<OverlayState, String> {
        self.overlay
            .lock()
            .map(|state| state.clone())
            .map_err(|_| "The overlay state is unavailable.".to_owned())
    }

    pub fn replace_overlay(&self, next: OverlayState) -> Result<(), String> {
        *self
            .overlay
            .lock()
            .map_err(|_| "The overlay state is unavailable.".to_owned())? = next;
        Ok(())
    }

    pub fn set_data_dir(&self, path: PathBuf) -> Result<(), String> {
        *self
            .data_dir
            .lock()
            .map_err(|_| "The data directory state is unavailable.".to_owned())? = Some(path);
        Ok(())
    }

    pub fn data_dir(&self) -> Result<PathBuf, String> {
        self.data_dir
            .lock()
            .map_err(|_| "The data directory state is unavailable.".to_owned())?
            .clone()
            .ok_or_else(|| "The Gloss data directory is not ready.".to_owned())
    }

    pub fn cancel_active_stream(&self) {
        if let Ok(mut guard) = self.active_stream.lock()
            && let Some((_, _, handle)) = guard.take()
        {
            handle.abort();
        }
    }

    pub fn cancel_stream_if_session(&self, session_id: &str) {
        if let Ok(mut guard) = self.active_stream.lock()
            && guard.as_ref().is_some_and(|(id, _, _)| id == session_id)
            && let Some((_, _, handle)) = guard.take()
        {
            handle.abort();
        }
    }

    pub fn replace_active_stream(
        &self,
        session_id: String,
        attempt_id: String,
        handle: AbortHandle,
    ) {
        if let Ok(mut guard) = self.active_stream.lock()
            && let Some((_, _, previous)) = guard.replace((session_id, attempt_id, handle))
        {
            previous.abort();
        }
    }

    pub fn clear_active_stream_if(&self, session_id: &str, attempt_id: &str) {
        if let Ok(mut guard) = self.active_stream.lock()
            && guard
                .as_ref()
                .is_some_and(|(sid, aid, _)| sid == session_id && aid == attempt_id)
        {
            guard.take();
        }
    }

    pub fn invalidate_http_client(&self) {
        if let Ok(mut guard) = self.http_client.lock() {
            *guard = None;
        }
    }

    pub fn invalidate_model_catalog(&self) {
        if let Ok(mut guard) = self.model_catalog.lock() {
            *guard = None;
        }
    }
}
