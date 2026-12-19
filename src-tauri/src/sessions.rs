use crate::{
    models::build_reasoning_payload,
    prompts,
    selection::SelectionEditability,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;
#[cfg(windows)]
use windows::{
    Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    core::PCWSTR,
};

pub const PROMPT_VERSION: u32 = 7;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionAction {
    #[serde(alias = "triage", alias = "translate")]
    Understand,
    #[serde(alias = "correct")]
    Write,
}

impl SessionAction {
    pub fn runtime_context(self, data_dir: &Path, selected_text: &str) -> Result<String, String> {
        match self {
            Self::Understand => prompts::understand_context(data_dir, selected_text),
            Self::Write => prompts::write_context(data_dir, selected_text),
        }
    }
}

fn is_ide_process(app: Option<&str>) -> bool {
    let Some(name) = app else {
        return false;
    };
    matches!(
        name,
        "code.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "idea64.exe"
            | "pycharm64.exe"
            | "webstorm64.exe"
            | "goland64.exe"
            | "rustrover64.exe"
            | "clion64.exe"
            | "devenv.exe"
            | "zed.exe"
            | "sublime_text.exe"
    )
}

/// First-principles intent inference combining text language signals and Windows UIA context:
/// - Any Chinese or mixed Chinese-English draft -> Write (produce natural English).
/// - Short English word/phrase (1-3 words) -> Understand (compact lookup card).
/// - English sentence/paragraph in an editable input (non-IDE) -> Write (polish/correct).
/// - English sentence/paragraph in read-only / unknown / IDE -> Understand (clean Chinese).
pub fn infer_default_action(
    text: &str,
    editability: SelectionEditability,
    source_app: Option<&str>,
) -> SessionAction {
    let mut cjk = 0usize;
    let mut latin = 0usize;
    for ch in text.chars() {
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch) {
            cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if cjk >= 2 || (cjk > 0 && cjk * 3 >= latin) {
        return SessionAction::Write;
    }

    let words = text.split_whitespace().count();
    if words <= 3 {
        return SessionAction::Understand;
    }

    if editability == SelectionEditability::Editable && !is_ide_process(source_app) {
        SessionAction::Write
    } else {
        SessionAction::Understand
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMetadata {
    pub session_id: String,
    pub action: SessionAction,
    pub selected_text: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub model: String,
    pub prompt_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessage {
    pub id: String,
    pub turn_id: String,
    pub role: MessageRole,
    pub content: String,
    pub timestamp: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intent: Option<MessageIntent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MessageIntent {
    ExplainSelection,
    GotIt,
    Breakdown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Pending,
    Completed,
    Failed,
    Incomplete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttemptRecord {
    pub id: String,
    pub turn_id: String,
    pub status: AttemptStatus,
    pub request: Value,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub transport_attempts: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_items: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSession {
    pub metadata: SessionMetadata,
    pub messages: Vec<StoredMessage>,
    pub attempts: Vec<AttemptRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub session_id: String,
    pub action: SessionAction,
    pub selected_text: String,
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub session_id: String,
    pub action: SessionAction,
    pub preview: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "_type", rename_all = "snake_case")]
enum PersistedRecord {
    Metadata {
        #[serde(flatten)]
        metadata: SessionMetadata,
    },
    Message {
        #[serde(flatten)]
        message: StoredMessage,
    },
    Attempt {
        #[serde(flatten)]
        attempt: AttemptRecord,
    },
}

#[derive(Serialize)]
#[serde(tag = "_type", rename_all = "snake_case")]
enum PersistedRecordRef<'a> {
    Metadata {
        #[serde(flatten)]
        metadata: &'a SessionMetadata,
    },
    Message {
        #[serde(flatten)]
        message: &'a StoredMessage,
    },
    Attempt {
        #[serde(flatten)]
        attempt: &'a AttemptRecord,
    },
}

impl ConversationSession {
    pub fn new(action: SessionAction, selected_text: String, model: String) -> (Self, String) {
        let now = Utc::now();
        let session_id = Uuid::new_v4().to_string();
        let turn_id = Uuid::new_v4().to_string();
        let first_message = StoredMessage {
            id: Uuid::new_v4().to_string(),
            turn_id: turn_id.clone(),
            role: MessageRole::User,
            content: selected_text.clone(),
            timestamp: now,
            intent: None,
            attempt_id: None,
        };
        (
            Self {
                metadata: SessionMetadata {
                    session_id,
                    action,
                    selected_text,
                    created_at: now,
                    updated_at: now,
                    model,
                    prompt_version: PROMPT_VERSION,
                },
                messages: vec![first_message],
                attempts: Vec::new(),
            },
            turn_id,
        )
    }

    pub fn view(&self) -> SessionView {
        SessionView {
            session_id: self.metadata.session_id.clone(),
            action: self.metadata.action,
            selected_text: self.metadata.selected_text.clone(),
            messages: self.messages.clone(),
        }
    }

    pub fn add_follow_up(&mut self, content: String) -> Result<String, String> {
        self.add_user_turn(content, None)
    }

    pub fn add_explain_selection(&mut self, content: String) -> Result<String, String> {
        self.add_user_turn(content, Some(MessageIntent::ExplainSelection))
    }

    pub fn add_got_it(&mut self, content: String) -> Result<String, String> {
        self.add_user_turn(content, Some(MessageIntent::GotIt))
    }

    pub fn add_breakdown(&mut self) -> Result<String, String> {
        self.add_user_turn("Breakdown".to_owned(), Some(MessageIntent::Breakdown))
    }

    fn add_user_turn(
        &mut self,
        content: String,
        intent: Option<MessageIntent>,
    ) -> Result<String, String> {
        if content.trim().is_empty() {
            return Err("Write a question before sending.".to_owned());
        }
        let turn_id = Uuid::new_v4().to_string();
        let now = Utc::now();
        self.messages.push(StoredMessage {
            id: Uuid::new_v4().to_string(),
            turn_id: turn_id.clone(),
            role: MessageRole::User,
            content,
            timestamp: now,
            intent,
            attempt_id: None,
        });
        self.metadata.updated_at = now;
        Ok(turn_id)
    }

    pub fn has_user_turn(&self, turn_id: &str) -> bool {
        self.messages
            .iter()
            .any(|message| message.turn_id == turn_id && message.role == MessageRole::User)
    }

    pub fn latest_retryable_turn_id(&self) -> Option<String> {
        let last_user_turn = self
            .messages
            .iter()
            .rev()
            .find(|message| {
                message.role == MessageRole::User && message.intent != Some(MessageIntent::GotIt)
            })?
            .turn_id
            .clone();
        Some(last_user_turn)
    }

    pub fn remove_assistant_for_turn(&mut self, turn_id: &str) {
        self.messages
            .retain(|msg| !(msg.role == MessageRole::Assistant && msg.turn_id == turn_id));
    }

    pub fn request_body(
        &mut self,
        data_dir: &Path,
        learner_profile: Option<&str>,
        model: &str,
        reasoning_effort: &str,
    ) -> Result<Value, String> {
        let mut input = Vec::new();
        for (index, message) in self.messages.iter().enumerate() {
            match message.role {
                MessageRole::User => input.push(json!({
                    "type": "message",
                    "role": "user",
                    "content": [{
                        "type": "input_text",
                        "text": match message.intent {
                            Some(MessageIntent::ExplainSelection) => {
                                prompts::explain_selection_context(data_dir, &message.content)?
                            }
                            Some(MessageIntent::GotIt) => {
                                prompts::got_it_context(data_dir, &message.content)?
                            }
                            Some(MessageIntent::Breakdown) => {
                                prompts::breakdown_context(data_dir)?
                            }
                            None if index == 0 => {
                                self.metadata.action.runtime_context(data_dir, &self.metadata.selected_text)?
                            }
                            None => message.content.clone(),
                        }
                    }],
                })),
                MessageRole::Assistant => {
                    let output_items = message
                        .attempt_id
                        .as_deref()
                        .and_then(|attempt_id| {
                            self.attempts.iter().find(|attempt| {
                                attempt.id == attempt_id
                                    && attempt.status == AttemptStatus::Completed
                            })
                        })
                        .map(|attempt| attempt.output_items.as_slice())
                        .unwrap_or_default();
                    if output_items.is_empty() {
                        input.push(json!({
                            "type": "message",
                            "role": "assistant",
                            "content": [{"type": "output_text", "text": message.content}],
                        }));
                    } else {
                        input.extend(output_items.iter().cloned());
                    }
                }
            }
        }
        for item in &mut input {
            if let Some(object) = item.as_object_mut() {
                object.remove("id");
            }
        }
        let has_assistant = self
            .messages
            .iter()
            .any(|message| message.role == MessageRole::Assistant);
        let reasoning = build_reasoning_payload(model, reasoning_effort, has_assistant);
        self.metadata.model = model.to_owned();
        let session_prefix: String = self.metadata.session_id.chars().take(8).collect();
        let cache_key = format!("gloss:{}:{session_prefix}", self.metadata.prompt_version);
        Ok(json!({
            "model": model,
            "store": false,
            "stream": true,
            "instructions": prompts::system(data_dir, learner_profile)?,
            "input": input,
            "include": ["reasoning.encrypted_content"],
            "reasoning": reasoning,
            "text": {"verbosity": "medium"},
            "prompt_cache_key": cache_key,
        }))
    }

    pub fn begin_attempt(&mut self, turn_id: &str, request: Value) -> Result<String, String> {
        if !self.has_user_turn(turn_id) {
            return Err("The requested turn does not exist.".to_owned());
        }
        let attempt_id = Uuid::new_v4().to_string();
        self.attempts.push(AttemptRecord {
            id: attempt_id.clone(),
            turn_id: turn_id.to_owned(),
            status: AttemptStatus::Pending,
            request,
            started_at: Utc::now(),
            finished_at: None,
            transport_attempts: 0,
            text: String::new(),
            response_id: None,
            output_items: Vec::new(),
            usage: None,
            error: None,
        });
        Ok(attempt_id)
    }

    pub fn complete_attempt(
        &mut self,
        attempt_id: &str,
        text: String,
        response_id: Option<String>,
        output_items: Vec<Value>,
        usage: Option<Value>,
        transport_attempts: u8,
    ) -> Result<(), String> {
        let attempt = self
            .attempts
            .iter_mut()
            .find(|attempt| attempt.id == attempt_id)
            .ok_or_else(|| "The response attempt does not exist.".to_owned())?;
        attempt.status = AttemptStatus::Completed;
        attempt.finished_at = Some(Utc::now());
        attempt.transport_attempts = transport_attempts;
        attempt.text = text.clone();
        attempt.response_id = response_id;
        attempt.output_items = output_items;
        attempt.usage = usage;
        let turn_id = attempt.turn_id.clone();
        self.messages.push(StoredMessage {
            id: Uuid::new_v4().to_string(),
            turn_id,
            role: MessageRole::Assistant,
            content: text,
            timestamp: Utc::now(),
            intent: None,
            attempt_id: Some(attempt_id.to_owned()),
        });
        self.metadata.updated_at = Utc::now();
        Ok(())
    }

    pub fn fail_attempt(
        &mut self,
        attempt_id: &str,
        partial: String,
        message: String,
        incomplete: bool,
        transport_attempts: u8,
    ) -> Result<(), String> {
        let attempt = self
            .attempts
            .iter_mut()
            .find(|attempt| attempt.id == attempt_id)
            .ok_or_else(|| "The response attempt does not exist.".to_owned())?;
        attempt.status = if incomplete {
            AttemptStatus::Incomplete
        } else {
            AttemptStatus::Failed
        };
        attempt.finished_at = Some(Utc::now());
        attempt.transport_attempts = transport_attempts;
        attempt.text = partial;
        attempt.error = Some(message);
        self.metadata.updated_at = Utc::now();
        Ok(())
    }
}

pub fn save_session(data_dir: &Path, session: &ConversationSession) -> Result<(), String> {
    let sessions_dir = data_dir.join("sessions");
    fs::create_dir_all(&sessions_dir)
        .map_err(|error| format!("Could not create the history folder: {error}"))?;
    let path = session_path(&sessions_dir, &session.metadata.session_id)?;
    let mut payload = Vec::with_capacity(4096);
    write_record_ref(
        &mut payload,
        &PersistedRecordRef::Metadata {
            metadata: &session.metadata,
        },
    )?;
    for message in &session.messages {
        write_record_ref(&mut payload, &PersistedRecordRef::Message { message })?;
    }
    for attempt in &session.attempts {
        write_record_ref(&mut payload, &PersistedRecordRef::Attempt { attempt })?;
    }
    atomic_write(&path, &payload)
}

pub fn load_session(data_dir: &Path, session_id: &str) -> Result<ConversationSession, String> {
    let path = session_path(&data_dir.join("sessions"), session_id)?;
    let file = fs::File::open(&path)
        .map_err(|error| format!("Could not open this history item: {error}"))?;
    let mut metadata = None;
    let mut messages = Vec::new();
    let mut attempts = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|error| format!("Could not read this history item: {error}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let record: PersistedRecord = serde_json::from_str(&line)
            .map_err(|error| format!("This history item is damaged: {error}"))?;
        match record {
            PersistedRecord::Metadata { metadata: value } => metadata = Some(value),
            PersistedRecord::Message { message } => messages.push(message),
            PersistedRecord::Attempt { attempt } => attempts.push(attempt),
        }
    }
    Ok(ConversationSession {
        metadata: metadata.ok_or_else(|| "This history item has no metadata.".to_owned())?,
        messages,
        attempts,
    })
}

pub fn list_sessions(data_dir: &Path) -> Result<Vec<SessionSummary>, String> {
    let sessions_dir = data_dir.join("sessions");
    if !sessions_dir.exists() {
        return Ok(Vec::new());
    }
    let mut summaries = Vec::new();
    for entry in fs::read_dir(&sessions_dir)
        .map_err(|error| format!("Could not read the history folder: {error}"))?
    {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        if entry.path().extension().and_then(OsStr::to_str) != Some("jsonl") {
            continue;
        }
        let file = match fs::File::open(entry.path()) {
            Ok(file) => file,
            Err(_) => continue,
        };
        let mut first = String::new();
        if BufReader::new(file).read_line(&mut first).is_err() {
            continue;
        }
        let record = match serde_json::from_str::<PersistedRecord>(&first) {
            Ok(record) => record,
            Err(_) => continue,
        };
        if let PersistedRecord::Metadata { metadata } = record {
            summaries.push(SessionSummary {
                session_id: metadata.session_id,
                action: metadata.action,
                preview: compact_preview(&metadata.selected_text),
                updated_at: metadata.updated_at,
            });
        }
    }
    summaries.sort_by_key(|summary| std::cmp::Reverse(summary.updated_at));
    Ok(summaries)
}

pub fn delete_session(data_dir: &Path, session_id: &str) -> Result<(), String> {
    let path = session_path(&data_dir.join("sessions"), session_id)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not delete this history item: {error}")),
    }
}

fn session_path(sessions_dir: &Path, session_id: &str) -> Result<PathBuf, String> {
    let parsed =
        Uuid::parse_str(session_id).map_err(|_| "The session ID is invalid.".to_owned())?;
    Ok(sessions_dir.join(format!("{parsed}.jsonl")))
}

fn write_record_ref(
    target: &mut Vec<u8>,
    record: &PersistedRecordRef<'_>,
) -> Result<(), String> {
    serde_json::to_writer(&mut *target, record)
        .map_err(|error| format!("Could not encode the history item: {error}"))?;
    target.push(b'\n');
    Ok(())
}

pub(crate) fn atomic_write(path: &Path, payload: &[u8]) -> Result<(), String> {
    atomic_write_with_commit(path, payload, commit_atomic_replace)
}

fn atomic_write_with_commit(
    path: &Path,
    payload: &[u8],
    commit: impl FnOnce(&Path, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "The history path has no parent folder.".to_owned())?;
    let temp = parent.join(format!(".{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("Could not create a temporary history file: {error}"))?;
        file.write_all(payload)
            .and_then(|_| file.flush())
            .and_then(|_| file.sync_all())
            .map_err(|error| format!("Could not save the history item: {error}"))?;
        drop(file);

        commit(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(windows)]
fn commit_atomic_replace(from: &Path, to: &Path) -> Result<(), String> {
    let from = wide_path(from);
    let to = wide_path(to);
    let mut last_error = None;
    for attempt in 0..5 {
        // SAFETY: both UTF-16 paths are NUL-terminated and point to files in the same folder.
        match unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(12 * (attempt + 1)));
                }
            }
        }
    }
    Err(format!(
        "Could not commit the history item: {}",
        last_error.unwrap()
    ))
}

#[cfg(not(windows))]
fn commit_atomic_replace(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from, to).map_err(|error| format!("Could not commit the history item: {error}"))
}

#[cfg(windows)]
fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn compact_preview(text: &str) -> String {
    const MAX_DISPLAY_WIDTH: usize = 44;

    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview = String::new();
    let mut display_width = 0;
    for character in one_line.chars() {
        let character_width = if character.is_ascii() { 1 } else { 2 };
        if display_width + character_width > MAX_DISPLAY_WIDTH {
            preview.push('…');
            break;
        }
        preview.push(character);
        display_width += character_width;
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DEFAULT_MODEL;

    fn test_dir() -> PathBuf {
        std::env::temp_dir().join(format!("gloss-test-{}", Uuid::new_v4()))
    }

    fn temp_files(path: &Path) -> Vec<PathBuf> {
        fs::read_dir(path)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "tmp"))
            .collect()
    }

    #[test]
    fn atomic_write_replaces_an_existing_file() {
        let dir = test_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, b"old settings").unwrap();

        atomic_write(&path, b"new settings").unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"new settings");
        assert!(temp_files(&dir).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_write_cleans_up_after_commit_failure_and_preserves_original() {
        let dir = test_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("oauth-token.json");
        fs::write(&path, b"original token").unwrap();

        let result = atomic_write_with_commit(&path, b"replacement token", |_, _| {
            Err("simulated commit failure".to_owned())
        });

        assert_eq!(result.unwrap_err(), "simulated commit failure");
        assert_eq!(fs::read(&path).unwrap(), b"original token");
        assert!(temp_files(&dir).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn request_contains_only_conversation_messages_as_input() {
        let (mut session, _) = ConversationSession::new(
            SessionAction::Understand,
            "I've been awarded the title.".to_owned(),
            DEFAULT_MODEL.to_owned(),
        );
        let data_dir = std::env::temp_dir().join(format!("gloss-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&data_dir).unwrap();
        let body = session
            .request_body(&data_dir, None, DEFAULT_MODEL, "low")
            .unwrap();
        fs::remove_dir_all(&data_dir).unwrap();
        assert_eq!(body["model"], DEFAULT_MODEL);
        assert_eq!(body["reasoning"]["effort"], "low");
        let initial = body["input"][0]["content"][0]["text"].as_str().unwrap();
        assert!(initial.contains("<runtime_context>"));
        assert!(initial.contains("I've been awarded the title."));
        assert!(
            body["instructions"]
                .as_str()
                .unwrap()
                .contains("conversational learning agent")
        );
        assert!(body.get("tools").is_none());
    }

    #[test]
    fn write_request_handles_chinese_mixed_and_english_drafts() {
        let (mut session, _) = ConversationSession::new(
            SessionAction::Write,
            "这个方案 make sense 但是 timeline 有点 tight".to_owned(),
            DEFAULT_MODEL.to_owned(),
        );
        let data_dir = std::env::temp_dir().join(format!("gloss-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&data_dir).unwrap();
        let body = session
            .request_body(&data_dir, None, DEFAULT_MODEL, "none")
            .unwrap();
        fs::remove_dir_all(&data_dir).unwrap();

        let initial = body["input"][0]["content"][0]["text"].as_str().unwrap();
        assert!(initial.contains("Do NOT add any heading"));
        assert!(initial.contains("timeline"));
    }

    #[test]
    fn intent_inference_routes_read_and_write_intelligently() {
        // Pure Chinese & mixed Chinglish -> Write
        assert_eq!(
            infer_default_action("我们下周二再同步一下", SelectionEditability::ReadOnly, None),
            SessionAction::Write
        );
        assert_eq!(
            infer_default_action(
                "我觉得这个方案 make sense 但是 timeline 有点 tight",
                SelectionEditability::Unknown,
                None
            ),
            SessionAction::Write
        );
        // Single word or short phrase -> Understand
        assert_eq!(
            infer_default_action("ballpark figure", SelectionEditability::Editable, Some("slack.exe")),
            SessionAction::Understand
        );
        // English sentence in editable non-IDE -> Write
        assert_eq!(
            infer_default_action(
                "I want to confirm if we can push back the deadline",
                SelectionEditability::Editable,
                Some("slack.exe")
            ),
            SessionAction::Write
        );
        // English sentence in IDE -> Understand
        assert_eq!(
            infer_default_action(
                "Returns an error if the socket is already closed",
                SelectionEditability::Editable,
                Some("code.exe")
            ),
            SessionAction::Understand
        );
        // English sentence in read-only browser -> Understand
        assert_eq!(
            infer_default_action(
                "That's an interesting approach, though I wonder if we considered edge cases.",
                SelectionEditability::ReadOnly,
                Some("chrome.exe")
            ),
            SessionAction::Understand
        );
    }

    #[test]
    fn legacy_action_names_deserialize_cleanly() {
        assert_eq!(
            serde_json::from_str::<SessionAction>(r#""triage""#).unwrap(),
            SessionAction::Understand
        );
        assert_eq!(
            serde_json::from_str::<SessionAction>(r#""translate""#).unwrap(),
            SessionAction::Understand
        );
        assert_eq!(
            serde_json::from_str::<SessionAction>(r#""correct""#).unwrap(),
            SessionAction::Write
        );
    }

    #[test]
    fn follow_up_and_breakdown_are_supported() {
        let (mut session, _) =
            ConversationSession::new(
                SessionAction::Understand,
                "Hello world".to_owned(),
                DEFAULT_MODEL.to_owned(),
            );
        assert!(session.add_breakdown().is_ok());
        assert!(session.add_follow_up("给个例句".to_owned()).is_ok());
    }

    #[test]
    fn preview_is_bounded_by_display_width() {
        let preview = compact_preview(&"学".repeat(30));
        assert_eq!(preview, format!("{}…", "学".repeat(22)));

        let mixed = compact_preview(&format!("{}{}", "a".repeat(40), "学".repeat(3)));
        assert_eq!(mixed, format!("{}学学…", "a".repeat(40)));
    }

    #[test]
    fn completed_output_items_are_replayed_without_response_ids() {
        let (mut session, turn_id) =
            ConversationSession::new(
                SessionAction::Understand,
                "Selected text".to_owned(),
                DEFAULT_MODEL.to_owned(),
            );
        let attempt_id = session
            .begin_attempt(&turn_id, json!({"request": true}))
            .unwrap();
        session
            .complete_attempt(
                &attempt_id,
                "Explanation".to_owned(),
                Some("resp_1".to_owned()),
                vec![json!({
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "Explanation"}]
                })],
                None,
                1,
            )
            .unwrap();
        session.add_follow_up("Why?".to_owned()).unwrap();
        let data_dir = std::env::temp_dir().join(format!("gloss-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&data_dir).unwrap();
        let body = session
            .request_body(&data_dir, None, "gpt-5.6-luna", "none")
            .unwrap();
        fs::remove_dir_all(&data_dir).unwrap();
        assert!(body["input"][1].get("id").is_none());
        assert_eq!(body["input"][1]["type"], "message");
        assert_eq!(
            body["input"].as_array().unwrap().last().unwrap()["content"][0]["text"],
            "Why?"
        );
        assert_eq!(body["reasoning"]["context"], "all_turns");
    }

    #[test]
    fn explain_selection_is_a_user_turn_with_runtime_context() {
        let (mut session, _) = ConversationSession::new(
            SessionAction::Understand,
            "Selected text".to_owned(),
            DEFAULT_MODEL.to_owned(),
        );
        session
            .add_explain_selection("been awarded".to_owned())
            .unwrap();
        let data_dir = std::env::temp_dir().join(format!("gloss-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&data_dir).unwrap();
        let body = session
            .request_body(&data_dir, None, DEFAULT_MODEL, "none")
            .unwrap();
        fs::remove_dir_all(&data_dir).unwrap();

        assert_eq!(session.messages[1].role, MessageRole::User);
        assert_eq!(
            session.messages[1].intent,
            Some(MessageIntent::ExplainSelection)
        );
        let shortcut = body["input"][1]["content"][0]["text"].as_str().unwrap();
        assert!(shortcut.contains("passage the learner selected"));
        assert!(shortcut.contains("been awarded"));
    }

    #[test]
    fn got_it_is_a_user_learning_signal_with_runtime_context() {
        let (mut session, _) = ConversationSession::new(
            SessionAction::Understand,
            "Selected text".to_owned(),
            DEFAULT_MODEL.to_owned(),
        );
        session.add_got_it("been awarded".to_owned()).unwrap();
        let data_dir = std::env::temp_dir().join(format!("gloss-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&data_dir).unwrap();
        let body = session
            .request_body(&data_dir, None, DEFAULT_MODEL, "none")
            .unwrap();
        fs::remove_dir_all(&data_dir).unwrap();

        assert_eq!(session.messages[1].role, MessageRole::User);
        assert_eq!(session.messages[1].intent, Some(MessageIntent::GotIt));
        let signal = body["input"][1]["content"][0]["text"].as_str().unwrap();
        assert!(signal.contains("newly learned and now understand"));
        assert!(signal.contains("been awarded"));
    }
}
