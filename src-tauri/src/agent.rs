use crate::{
    app_state::{AppState, OverlayState},
    models, overlay, profile, responses,
    selection::{SelectionCapture, SelectionEditability},
    sessions::{
        self, ConversationSession, MessageRole, SessionAction, SessionSummary, SessionView,
        infer_default_action,
    },
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

const MAX_CACHED_SESSIONS: usize = 24;

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AgentEvent {
    Started {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "attemptId")]
        attempt_id: String,
    },
    Completed {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "attemptId")]
        attempt_id: String,
        session: SessionView,
    },
    Failed {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "attemptId")]
        attempt_id: String,
        message: String,
        partial: String,
        incomplete: bool,
    },
}

#[tauri::command]
pub async fn start_action(
    app: AppHandle,
    state: State<'_, AppState>,
    action: SessionAction,
    text: Option<String>,
) -> Result<SessionView, String> {
    state.cancel_active_stream();

    let source_text = match text.map(|value| value.trim().to_owned()) {
        Some(value) if !value.is_empty() => {
            let prev = match state.overlay_snapshot().ok() {
                Some(OverlayState::Ready { selection, .. }) if selection.text == value => {
                    Some(selection)
                }
                _ => None,
            };
            let next_selection = match prev {
                Some(existing) => existing,
                None => SelectionCapture {
                    text: value.clone(),
                    anchor: None,
                    editability: SelectionEditability::Unknown,
                    source_app: None,
                    target_hwnd: 0,
                },
            };
            let inferred = infer_default_action(
                &next_selection.text,
                next_selection.editability,
                next_selection.source_app.as_deref(),
            );
            let _ = state.replace_overlay(OverlayState::Ready {
                selection: next_selection,
                inferred_action: inferred,
            });
            value
        }
        _ => match state.overlay_snapshot()? {
            OverlayState::Ready { selection, .. } => selection.text,
            OverlayState::CaptureError { message } => return Err(message),
            OverlayState::Idle => {
                return Err("Select or enter text first.".to_owned());
            }
        },
    };

    let resolved_model = models::resolve_active_model(&state);
    let (session, turn_id) =
        ConversationSession::new(action, source_text, resolved_model.model);
    let session_id = session.metadata.session_id.clone();
    let view = session.view();
    {
        let mut sessions = state.sessions.lock().await;
        prune_session_cache(&mut sessions, Some(&session_id));
        sessions.insert(session_id.clone(), session);
    }
    *state
        .active_session_id
        .lock()
        .map_err(|_| "The active session state is unavailable.".to_owned())? =
        Some(session_id.clone());
    overlay::ensure_card_open(&app)?;
    begin_turn(app, session_id, turn_id).await?;
    Ok(view)
}

#[tauri::command]
pub async fn submit_follow_up(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
) -> Result<SessionView, String> {
    state.cancel_active_stream();
    let session_id = active_session_id(&state)?;
    ensure_session_cached(&state, &session_id).await?;
    let (turn_id, view) = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&session_id)
            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
        let turn_id = session.add_follow_up(content)?;
        (turn_id, session.view())
    };
    begin_turn(app, session_id, turn_id).await?;
    Ok(view)
}

#[tauri::command]
pub async fn request_breakdown(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SessionView, String> {
    state.cancel_active_stream();
    let session_id = active_session_id(&state)?;
    ensure_session_cached(&state, &session_id).await?;
    let (turn_id, view) = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&session_id)
            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
        let turn_id = session.add_breakdown()?;
        (turn_id, session.view())
    };
    begin_turn(app, session_id, turn_id).await?;
    Ok(view)
}

#[tauri::command]
pub async fn explain_selection(
    app: AppHandle,
    state: State<'_, AppState>,
    selected_text: String,
) -> Result<SessionView, String> {
    state.cancel_active_stream();
    let session_id = active_session_id(&state)?;
    ensure_session_cached(&state, &session_id).await?;
    let (turn_id, view) = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&session_id)
            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
        let turn_id = session.add_explain_selection(selected_text)?;
        (turn_id, session.view())
    };
    begin_turn(app, session_id, turn_id).await?;
    Ok(view)
}

#[tauri::command]
pub async fn mark_got_it(
    app: AppHandle,
    state: State<'_, AppState>,
    selected_text: String,
) -> Result<(), String> {
    let session_id = active_session_id(&state)?;
    ensure_session_cached(&state, &session_id).await?;
    let (view, persisted) = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&session_id)
            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
        session.add_got_it(selected_text)?;
        (session.view(), session.clone())
    };
    persist_session_async(&state, persisted).await?;
    profile::queue_update(app, view);
    Ok(())
}

#[tauri::command]
pub async fn retry_turn(app: AppHandle, state: State<'_, AppState>) -> Result<SessionView, String> {
    state.cancel_active_stream();
    let session_id = active_session_id(&state)?;
    ensure_session_cached(&state, &session_id).await?;
    let (turn_id, view) = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&session_id)
            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
        let turn_id = session
            .latest_retryable_turn_id()
            .ok_or_else(|| "There is no turn to retry.".to_owned())?;
        session.remove_assistant_for_turn(&turn_id);
        (turn_id, session.view())
    };
    begin_turn(app, session_id, turn_id).await?;
    Ok(view)
}

#[tauri::command]
pub async fn cancel_stream(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_active_stream();
    Ok(())
}

#[tauri::command]
pub async fn get_active_session(state: State<'_, AppState>) -> Result<Option<SessionView>, String> {
    let session_id = state
        .active_session_id
        .lock()
        .map_err(|_| "The active session state is unavailable.".to_owned())?
        .clone();
    let Some(session_id) = session_id else {
        return Ok(None);
    };
    ensure_session_cached(&state, &session_id).await?;
    let sessions = state.sessions.lock().await;
    Ok(sessions.get(&session_id).map(ConversationSession::view))
}

#[tauri::command]
pub async fn list_history(state: State<'_, AppState>) -> Result<Vec<SessionSummary>, String> {
    let data_dir = state.data_dir()?;
    tauri::async_runtime::spawn_blocking(move || sessions::list_sessions(&data_dir))
        .await
        .map_err(|error| format!("Could not read history: {error}"))?
}

#[tauri::command]
pub async fn load_history(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<SessionView, String> {
    state.cancel_active_stream();
    let data_dir = state.data_dir()?;
    let id = session_id.clone();
    let session =
        tauri::async_runtime::spawn_blocking(move || sessions::load_session(&data_dir, &id))
            .await
            .map_err(|error| format!("Could not load history: {error}"))??;
    let view = session.view();
    let inferred = infer_default_action(&view.selected_text, SelectionEditability::Unknown, None);
    let _ = state.replace_overlay(OverlayState::Ready {
        selection: SelectionCapture {
            text: view.selected_text.clone(),
            anchor: None,
            editability: SelectionEditability::Unknown,
            source_app: None,
            target_hwnd: 0,
        },
        inferred_action: inferred,
    });
    {
        let mut sessions = state.sessions.lock().await;
        prune_session_cache(&mut sessions, Some(&session_id));
        sessions.insert(session_id.clone(), session);
    }
    *state
        .active_session_id
        .lock()
        .map_err(|_| "The active session state is unavailable.".to_owned())? = Some(session_id);
    overlay::ensure_card_open(&app)?;
    Ok(view)
}

#[tauri::command]
pub async fn delete_history(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    state.cancel_stream_if_session(&session_id);
    let data_dir = state.data_dir()?;
    let id = session_id.clone();
    tauri::async_runtime::spawn_blocking(move || sessions::delete_session(&data_dir, &id))
        .await
        .map_err(|error| format!("Could not delete history: {error}"))??;
    state.sessions.lock().await.remove(&session_id);
    let mut active = state
        .active_session_id
        .lock()
        .map_err(|_| "The active session state is unavailable.".to_owned())?;
    if active.as_deref() == Some(&session_id) {
        *active = None;
    }
    Ok(())
}

async fn begin_turn(app: AppHandle, session_id: String, turn_id: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let data_dir = state.data_dir()?;
    let profile_dir = data_dir.clone();
    let learner_profile =
        tauri::async_runtime::spawn_blocking(move || profile::read_for_prompt_in(&profile_dir))
            .await
            .map_err(|error| format!("Could not read the learner profile: {error}"))??;
    let resolved_model = models::resolve_active_model(&state);
    ensure_session_cached(&state, &session_id).await?;
    let (attempt_id, request, persisted) = {
        let mut all_sessions = state.sessions.lock().await;
        let session = all_sessions
            .get_mut(&session_id)
            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
        let request = session.request_body(
            &data_dir,
            learner_profile.as_deref(),
            &resolved_model.model,
            &resolved_model.reasoning_effort,
        )?;
        let attempt_id = session.begin_attempt(&turn_id, request.clone())?;
        (attempt_id, request, session.clone())
    };
    persist_session_async(&state, persisted).await?;
    let _ = app.emit(
        "agent-event",
        AgentEvent::Started {
            session_id: session_id.clone(),
            attempt_id: attempt_id.clone(),
        },
    );

    let task_session_id = session_id.clone();
    let task_attempt_id = attempt_id.clone();
    let task_app = app.clone();
    let join_handle = tauri::async_runtime::spawn(async move {
        let state = task_app.state::<AppState>();
        let outcome = responses::stream_response(
            &task_app,
            &state,
            &task_session_id,
            &task_attempt_id,
            &request,
            true,
        )
        .await;

        state.clear_active_stream_if(&task_session_id, &task_attempt_id);

        match outcome {
            Ok(response) => {
                let result = async {
                    ensure_session_cached(&state, &task_session_id).await?;
                    let (view, persisted) = {
                        let mut all_sessions = state.sessions.lock().await;
                        let session = all_sessions
                            .get_mut(&task_session_id)
                            .ok_or_else(|| "The Gloss session is unavailable.".to_owned())?;
                        session.complete_attempt(
                            &task_attempt_id,
                            response.text,
                            response.response_id,
                            response.output_items,
                            response.usage,
                            response.transport_attempts,
                        )?;
                        (session.view(), session.clone())
                    };
                    persist_session_async(&state, persisted).await?;
                    Ok::<SessionView, String>(view)
                }
                .await;
                match result {
                    Ok(session) => {
                        let user_turns = session
                            .messages
                            .iter()
                            .filter(|message| message.role == MessageRole::User)
                            .count();
                        if user_turns >= 2 {
                            profile::queue_update(task_app.clone(), session.clone());
                        }
                        let _ = task_app.emit(
                            "agent-event",
                            AgentEvent::Completed {
                                session_id: task_session_id,
                                attempt_id: task_attempt_id,
                                session,
                            },
                        );
                    }
                    Err(message) => {
                        let _ = task_app.emit(
                            "agent-event",
                            AgentEvent::Failed {
                                session_id: task_session_id,
                                attempt_id: task_attempt_id,
                                message,
                                partial: String::new(),
                                incomplete: false,
                            },
                        );
                    }
                }
            }
            Err(failure) => {
                let persisted = {
                    let mut all_sessions = state.sessions.lock().await;
                    all_sessions
                        .get_mut(&task_session_id)
                        .and_then(|session| {
                            session
                                .fail_attempt(
                                    &task_attempt_id,
                                    failure.partial.clone(),
                                    failure.message.clone(),
                                    failure.incomplete,
                                    failure.transport_attempts,
                                )
                                .ok()?;
                            Some(session.clone())
                        })
                };
                if let Some(session) = persisted {
                    let _ = persist_session_async(&state, session).await;
                }
                let _ = task_app.emit(
                    "agent-event",
                    AgentEvent::Failed {
                        session_id: task_session_id,
                        attempt_id: task_attempt_id,
                        message: failure.message,
                        partial: failure.partial,
                        incomplete: failure.incomplete,
                    },
                );
            }
        }
    });

    state.replace_active_stream(session_id, attempt_id, join_handle.inner().abort_handle());
    Ok(())
}

fn active_session_id(state: &AppState) -> Result<String, String> {
    state
        .active_session_id
        .lock()
        .map_err(|_| "The active session state is unavailable.".to_owned())?
        .clone()
        .ok_or_else(|| "There is no active Gloss session.".to_owned())
}

async fn ensure_session_cached(state: &AppState, session_id: &str) -> Result<(), String> {
    if state.sessions.lock().await.contains_key(session_id) {
        return Ok(());
    }
    let data_dir = state.data_dir()?;
    let id = session_id.to_owned();
    let loaded =
        tauri::async_runtime::spawn_blocking(move || sessions::load_session(&data_dir, &id))
            .await
            .map_err(|error| format!("Could not load session: {error}"))??;
    let mut sessions = state.sessions.lock().await;
    prune_session_cache(&mut sessions, Some(session_id));
    sessions.insert(session_id.to_owned(), loaded);
    Ok(())
}

fn prune_session_cache(
    sessions: &mut std::collections::HashMap<String, ConversationSession>,
    keep_id: Option<&str>,
) {
    while sessions.len() >= MAX_CACHED_SESSIONS {
        let oldest = sessions
            .iter()
            .filter(|(id, _)| Some(id.as_str()) != keep_id)
            .min_by_key(|(_, session)| session.metadata.updated_at)
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => {
                sessions.remove(&id);
            }
            None => break,
        }
    }
}

async fn persist_session_async(
    state: &AppState,
    session: ConversationSession,
) -> Result<(), String> {
    let data_dir = state.data_dir()?;
    tauri::async_runtime::spawn_blocking(move || sessions::save_session(&data_dir, &session))
        .await
        .map_err(|error| format!("Could not save session: {error}"))?
}
