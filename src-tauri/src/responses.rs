use crate::{app_state::AppState, network, oauth};
use futures_util::StreamExt;
use rand::Rng;
use reqwest::{StatusCode, header};
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const RESPONSES_URL: &str = "https://chatgpt.com/backend-api/codex/responses";
const MAX_AUTOMATIC_RETRIES: u8 = 2;
const DELTA_FLUSH_INTERVAL: Duration = Duration::from_millis(33);
const USER_AGENT: &str = concat!("Gloss/", env!("CARGO_PKG_VERSION"));

#[derive(Debug)]
pub struct StreamResult {
    pub text: String,
    pub response_id: Option<String>,
    pub output_items: Vec<Value>,
    pub usage: Option<Value>,
    pub transport_attempts: u8,
}

#[derive(Debug)]
pub struct StreamFailure {
    pub message: String,
    pub partial: String,
    pub incomplete: bool,
    pub transport_attempts: u8,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AgentEvent<'a> {
    Delta {
        #[serde(rename = "sessionId")]
        session_id: &'a str,
        #[serde(rename = "attemptId")]
        attempt_id: &'a str,
        delta: &'a str,
    },
}

#[derive(Default)]
struct ParsedStream {
    text: String,
    response_id: Option<String>,
    output_items: Vec<Value>,
    usage: Option<Value>,
    completed: bool,
    terminal_error: Option<String>,
}

struct DeltaBatcher {
    buffer: String,
    last_emit: Option<Instant>,
}

impl DeltaBatcher {
    fn new() -> Self {
        Self {
            buffer: String::new(),
            last_emit: None,
        }
    }

    fn push(
        &mut self,
        app: &AppHandle,
        session_id: &str,
        attempt_id: &str,
        delta: &str,
        emit_deltas: bool,
    ) {
        if !emit_deltas || delta.is_empty() {
            return;
        }
        self.buffer.push_str(delta);
        let should_flush = match self.last_emit {
            None => true, // Immediate TTFT on very first token
            Some(prev) => prev.elapsed() >= DELTA_FLUSH_INTERVAL,
        };
        if should_flush {
            self.flush(app, session_id, attempt_id, emit_deltas);
        }
    }

    fn flush(
        &mut self,
        app: &AppHandle,
        session_id: &str,
        attempt_id: &str,
        emit_deltas: bool,
    ) {
        if !emit_deltas || self.buffer.is_empty() {
            self.buffer.clear();
            return;
        }
        let _ = app.emit(
            "agent-event",
            AgentEvent::Delta {
                session_id,
                attempt_id,
                delta: &self.buffer,
            },
        );
        self.buffer.clear();
        self.last_emit = Some(Instant::now());
    }
}

pub async fn stream_response(
    app: &AppHandle,
    state: &AppState,
    session_id: &str,
    attempt_id: &str,
    request_body: &Value,
    emit_deltas: bool,
) -> Result<StreamResult, StreamFailure> {
    let client = network::build_client(state, Duration::from_secs(10), Duration::from_secs(180))
        .map_err(|message| failure(&message, 0))?;
    let mut automatic_retries = 0_u8;
    let mut transport_attempts = 0_u8;
    let mut force_refresh_next = false;
    let mut unauthorized_refresh_used = false;

    loop {
        transport_attempts += 1;
        let token = oauth::valid_token(state, force_refresh_next)
            .await
            .map_err(|message| failure(&message, transport_attempts))?;
        force_refresh_next = false;
        let response = client
            .post(RESPONSES_URL)
            .timeout(Duration::from_secs(180))
            .bearer_auth(&token.access_token)
            .header("chatgpt-account-id", &token.account_id)
            .header("OpenAI-Beta", "responses=experimental")
            .header("originator", "gloss")
            .header(header::USER_AGENT, USER_AGENT)
            .header(header::ACCEPT, "text/event-stream")
            .json(request_body)
            .send()
            .await;

        let response = match response {
            Ok(response) => response,
            Err(error) => {
                if automatic_retries < MAX_AUTOMATIC_RETRIES {
                    automatic_retries += 1;
                    retry_delay(automatic_retries, None).await;
                    continue;
                }
                return Err(StreamFailure {
                    message: friendly_transport_error(&error),
                    partial: String::new(),
                    incomplete: false,
                    transport_attempts,
                });
            }
        };

        if response.status() == StatusCode::UNAUTHORIZED && !unauthorized_refresh_used {
            unauthorized_refresh_used = true;
            force_refresh_next = true;
            continue;
        }

        if !response.status().is_success() {
            let status = response.status();
            let retry_after = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok());
            if is_transient_status(status) && automatic_retries < MAX_AUTOMATIC_RETRIES {
                automatic_retries += 1;
                retry_delay(automatic_retries, retry_after).await;
                continue;
            }
            let detail = response
                .json::<Value>()
                .await
                .ok()
                .and_then(|body| response_error_message(&body));
            return Err(StreamFailure {
                message: friendly_http_error(status, detail.as_deref()),
                partial: String::new(),
                incomplete: false,
                transport_attempts,
            });
        }

        let mut parsed = ParsedStream::default();
        let mut batcher = DeltaBatcher::new();
        let mut pending = Vec::new();
        let mut stream = response.bytes_stream();
        let mut stream_error = None;
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(chunk) => {
                    pending.extend_from_slice(&chunk);
                    for event in drain_sse_events(&mut pending) {
                        if let Err(message) = handle_sse_event(
                            app,
                            session_id,
                            attempt_id,
                            &event,
                            &mut parsed,
                            &mut batcher,
                            emit_deltas,
                        ) {
                            stream_error = Some(message);
                            break;
                        }
                    }
                    if stream_error.is_some() || parsed.completed || parsed.terminal_error.is_some()
                    {
                        break;
                    }
                }
                Err(error) => {
                    stream_error = Some(friendly_transport_error(&error));
                    break;
                }
            }
        }
        if stream_error.is_none() && !pending.is_empty() {
            let mut final_event = pending;
            if !final_event.ends_with(b"\n\n") && !final_event.ends_with(b"\r\n\r\n") {
                final_event.extend_from_slice(b"\n\n");
            }
            for event in drain_sse_events(&mut final_event) {
                if let Err(message) = handle_sse_event(
                    app,
                    session_id,
                    attempt_id,
                    &event,
                    &mut parsed,
                    &mut batcher,
                    emit_deltas,
                ) {
                    stream_error = Some(message);
                    break;
                }
            }
        }
        batcher.flush(app, session_id, attempt_id, emit_deltas);

        if let Some(message) = parsed.terminal_error {
            // Deterministic server terminal errors (response.failed / incomplete / error) are not auto-retried.
            return Err(StreamFailure {
                message,
                partial: parsed.text,
                incomplete: true,
                transport_attempts,
            });
        }
        if let Some(message) = stream_error {
            if parsed.text.is_empty() && automatic_retries < MAX_AUTOMATIC_RETRIES {
                automatic_retries += 1;
                retry_delay(automatic_retries, None).await;
                continue;
            }
            return Err(StreamFailure {
                message,
                partial: parsed.text,
                incomplete: true,
                transport_attempts,
            });
        }
        if !parsed.completed {
            if parsed.text.is_empty() && automatic_retries < MAX_AUTOMATIC_RETRIES {
                automatic_retries += 1;
                retry_delay(automatic_retries, None).await;
                continue;
            }
            return Err(StreamFailure {
                message: "The response ended before it was complete. You can retry safely."
                    .to_owned(),
                partial: parsed.text,
                incomplete: true,
                transport_attempts,
            });
        }
        return Ok(StreamResult {
            text: parsed.text,
            response_id: parsed.response_id,
            output_items: parsed.output_items,
            usage: parsed.usage,
            transport_attempts,
        });
    }
}

fn handle_sse_event(
    app: &AppHandle,
    session_id: &str,
    attempt_id: &str,
    event: &[u8],
    parsed: &mut ParsedStream,
    batcher: &mut DeltaBatcher,
    emit_deltas: bool,
) -> Result<(), String> {
    let event = std::str::from_utf8(event)
        .map_err(|_| "ChatGPT returned an invalid streaming response.".to_owned())?
        .replace("\r\n", "\n");
    let data = event
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim_start)
        .collect::<Vec<_>>()
        .join("\n");
    if data.is_empty() || data == "[DONE]" {
        return Ok(());
    }
    let value: Value = serde_json::from_str(&data)
        .map_err(|_| "ChatGPT returned an invalid streaming event.".to_owned())?;
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match event_type {
        "response.output_text.delta" | "response.refusal.delta" => {
            if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                parsed.text.push_str(delta);
                batcher.push(app, session_id, attempt_id, delta, emit_deltas);
            }
        }
        "response.output_item.done" => {
            if let Some(item) = value.get("item") {
                parsed.output_items.push(item.clone());
            }
        }
        "response.completed" => {
            if let Some(response) = value.get("response") {
                parsed.response_id = response
                    .get("id")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                if let Some(output) = response.get("output").and_then(Value::as_array) {
                    parsed.output_items = output.clone();
                    if parsed.text.is_empty() {
                        parsed.text = extract_output_text(output);
                    }
                }
                parsed.usage = response.get("usage").cloned();
            }
            parsed.completed = true;
        }
        "response.incomplete" => {
            parsed.terminal_error = Some(
                value
                    .pointer("/response/incomplete_details/reason")
                    .and_then(Value::as_str)
                    .map(|reason| format!("The response was incomplete ({reason})."))
                    .unwrap_or_else(|| {
                        "The response was incomplete. You can retry safely.".to_owned()
                    }),
            );
        }
        "response.failed" => {
            parsed.terminal_error = Some(
                value
                    .pointer("/response/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("ChatGPT could not complete this response.")
                    .to_owned(),
            );
        }
        "error" => {
            parsed.terminal_error = Some(
                value
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("ChatGPT returned an error.")
                    .to_owned(),
            );
        }
        _ => {}
    }
    Ok(())
}

fn extract_output_text(output_items: &[Value]) -> String {
    let mut result = String::new();
    for item in output_items {
        if let Some(content) = item.get("content").and_then(Value::as_array) {
            for part in content {
                if matches!(
                    part.get("type").and_then(Value::as_str),
                    Some("output_text" | "refusal")
                ) && let Some(text) = part.get("text").and_then(Value::as_str)
                {
                    result.push_str(text);
                }
            }
        }
    }
    result
}

fn drain_sse_events(buffer: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut events = Vec::new();
    loop {
        let lf = buffer
            .windows(2)
            .position(|window| window == b"\n\n")
            .map(|index| (index, 2));
        let crlf = buffer
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|index| (index, 4));
        let boundary = match (lf, crlf) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        };
        let Some((index, separator_len)) = boundary else {
            break;
        };
        let event = buffer[..index].to_vec();
        buffer.drain(..index + separator_len);
        if !event.is_empty() {
            events.push(event);
        }
    }
    events
}

fn is_transient_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 409 | 429) || status.is_server_error()
}

async fn retry_delay(attempt: u8, retry_after_secs: Option<u64>) {
    let base_ms = retry_after_secs
        .map(|seconds| seconds.saturating_mul(1_000))
        .unwrap_or_else(|| 450_u64.saturating_mul(2_u64.pow((attempt - 1) as u32)));
    let jitter = rand::rng().random_range(0..=220_u64);
    tokio::time::sleep(Duration::from_millis((base_ms + jitter).min(10_000))).await;
}

fn response_error_message(body: &Value) -> Option<String> {
    body.pointer("/error/message")
        .or_else(|| body.get("detail"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn friendly_http_error(status: StatusCode, detail: Option<&str>) -> String {
    match status.as_u16() {
        400 | 422 => detail
            .unwrap_or("The request was not accepted by ChatGPT.")
            .to_owned(),
        401 => "Your ChatGPT sign-in expired. Sign in again and retry.".to_owned(),
        403 => "This ChatGPT account cannot use the requested Codex model.".to_owned(),
        404 => "The Codex Responses endpoint or model is unavailable.".to_owned(),
        429 => "ChatGPT is busy or your account is rate-limited. Try again shortly.".to_owned(),
        code if code >= 500 => "ChatGPT is temporarily unavailable. Try again shortly.".to_owned(),
        code => detail
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("ChatGPT returned HTTP {code}.")),
    }
}

fn friendly_transport_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "The ChatGPT request timed out. Check your connection and retry.".to_owned()
    } else if error.is_connect() {
        "Gloss couldn't reach ChatGPT. Check your connection and retry.".to_owned()
    } else {
        "The ChatGPT connection ended unexpectedly. You can retry safely.".to_owned()
    }
}

fn failure(message: &str, transport_attempts: u8) -> StreamFailure {
    StreamFailure {
        message: message.to_owned(),
        partial: String::new(),
        incomplete: false,
        transport_attempts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drains_lf_and_crlf_events_in_order() {
        let mut input =
            b"data: {\"type\":\"a\"}\r\n\r\ndata: {\"type\":\"b\"}\n\ntail".to_vec();
        let events = drain_sse_events(&mut input);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], b"data: {\"type\":\"a\"}");
        assert_eq!(events[1], b"data: {\"type\":\"b\"}");
        assert_eq!(input, b"tail");
    }

    #[test]
    fn recognizes_only_agreed_transient_statuses() {
        assert!(is_transient_status(StatusCode::TOO_MANY_REQUESTS));
        assert!(is_transient_status(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(!is_transient_status(StatusCode::FORBIDDEN));
        assert!(!is_transient_status(StatusCode::UNPROCESSABLE_ENTITY));
    }
}
