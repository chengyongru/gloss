use crate::{app_state::AppState, diagnostics, network, oauth};
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use tauri::State;

pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";
const MODELS_URL: &str = "https://chatgpt.com/backend-api/codex/models";
// Matches nanobot: avoid restricting model discovery to a pinned Codex CLI release.
const CLIENT_VERSION: &str = "99.99.99";
const USER_AGENT: &str = concat!("Gloss/", env!("CARGO_PKG_VERSION"));
const CATALOG_TTL: Duration = Duration::from_secs(15 * 60);

const PREFERRED_DEFAULT_ORDER: &[&str] = &[
    "gpt-6.2-sol",
    "gpt-6.1-sol",
    "gpt-6-luna",
    "gpt-6-sol",
    "gpt-5.6-sol",
    "gpt-5.6-luna",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodexModelInfo {
    pub id: String,
    pub label: String,
    pub description: String,
    pub reasoning_efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub supports_ultrafast: bool,
}

#[derive(Debug, Clone)]
pub struct CachedModelCatalog {
    pub models: Vec<CodexModelInfo>,
    pub is_live: bool,
    pub fetched_at: Instant,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogSnapshot {
    pub models: Vec<CodexModelInfo>,
    pub source: String,
    pub active_model: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelSpec {
    pub model: String,
    pub reasoning_effort: String,
}

pub fn fallback_models() -> Vec<CodexModelInfo> {
    vec![
        CodexModelInfo {
            id: "gpt-6.2-sol".to_owned(),
            label: "GPT-6.2 Sol".to_owned(),
            description: "Balanced everyday model for writing & nuance.".to_owned(),
            reasoning_efforts: vec![
                "none".to_owned(),
                "low".to_owned(),
                "medium".to_owned(),
                "high".to_owned(),
            ],
            default_effort: Some("medium".to_owned()),
            supports_ultrafast: true,
        },
        CodexModelInfo {
            id: "gpt-6-luna".to_owned(),
            label: "GPT-6 Luna".to_owned(),
            description: "Fast, lightweight model for instant lookups.".to_owned(),
            reasoning_efforts: vec![
                "none".to_owned(),
                "low".to_owned(),
                "medium".to_owned(),
                "high".to_owned(),
            ],
            default_effort: Some("low".to_owned()),
            supports_ultrafast: false,
        },
        CodexModelInfo {
            id: "gpt-6.3-astra".to_owned(),
            label: "GPT-6.3 Astra".to_owned(),
            description: "Highest-intelligence frontier model.".to_owned(),
            reasoning_efforts: vec![
                "low".to_owned(),
                "medium".to_owned(),
                "high".to_owned(),
                "xhigh".to_owned(),
            ],
            default_effort: Some("medium".to_owned()),
            supports_ultrafast: false,
        },
        CodexModelInfo {
            id: "gpt-5.6-sol".to_owned(),
            label: "GPT-5.6 Sol".to_owned(),
            description: "Previous-generation balanced model.".to_owned(),
            reasoning_efforts: vec![
                "none".to_owned(),
                "low".to_owned(),
                "medium".to_owned(),
                "high".to_owned(),
            ],
            default_effort: None,
            supports_ultrafast: false,
        },
        CodexModelInfo {
            id: "gpt-5.6-luna".to_owned(),
            label: "GPT-5.6 Luna".to_owned(),
            description: "Previous-generation fast model.".to_owned(),
            reasoning_efforts: vec![
                "none".to_owned(),
                "low".to_owned(),
                "medium".to_owned(),
                "high".to_owned(),
            ],
            default_effort: None,
            supports_ultrafast: false,
        },
    ]
}

fn find_model<'a>(models: &'a [CodexModelInfo], id: &str) -> Option<&'a CodexModelInfo> {
    models
        .iter()
        .find(|model| model.id.eq_ignore_ascii_case(id))
}

/// Picks the lowest-latency valid reasoning effort for a model so Gloss maintains instant TTFT
/// while never sending an unsupported effort (like `"none"` on models whose floor is `"low"`).
pub fn fastest_reasoning_effort(model: &CodexModelInfo) -> String {
    for preferred in ["none", "minimal", "low"] {
        if model
            .reasoning_efforts
            .iter()
            .any(|effort| effort.eq_ignore_ascii_case(preferred))
        {
            return preferred.to_owned();
        }
    }
    if let Some(default_effort) = model
        .default_effort
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return default_effort.to_ascii_lowercase();
    }
    if let Some(first) = model.reasoning_efforts.first() {
        return first.to_ascii_lowercase();
    }
    "low".to_owned()
}

pub fn build_reasoning_payload(model: &str, effort: &str, has_assistant_turn: bool) -> Value {
    if has_assistant_turn && model.to_ascii_lowercase().contains("gpt-5.6") {
        json!({ "effort": effort, "context": "all_turns" })
    } else {
        json!({ "effort": effort })
    }
}

pub fn resolve_model_from_catalog(
    configured: &str,
    catalog: &[CodexModelInfo],
    is_live: bool,
) -> ResolvedModelSpec {
    let trimmed = configured.trim();
    let requested = if trimmed.is_empty() {
        DEFAULT_MODEL
    } else {
        trimmed
    };

    if let Some(found) = find_model(catalog, requested) {
        return ResolvedModelSpec {
            model: found.id.clone(),
            reasoning_effort: fastest_reasoning_effort(found),
        };
    }

    // If the user hasn't customized away from the default and the live account catalog
    // doesn't expose `DEFAULT_MODEL`, automatically pick the best available model so
    // requests succeed out of the box without 403/404 surprises.
    if is_live && requested.eq_ignore_ascii_case(DEFAULT_MODEL) {
        for candidate in PREFERRED_DEFAULT_ORDER {
            if let Some(found) = find_model(catalog, candidate) {
                return ResolvedModelSpec {
                    model: found.id.clone(),
                    reasoning_effort: fastest_reasoning_effort(found),
                };
            }
        }
        if let Some(first) = catalog.first() {
            return ResolvedModelSpec {
                model: first.id.clone(),
                reasoning_effort: fastest_reasoning_effort(first),
            };
        }
    }

    // Custom or uncached model ID: check built-in metadata before defaulting effort safely.
    let builtins = fallback_models();
    if let Some(found) = find_model(&builtins, requested) {
        return ResolvedModelSpec {
            model: found.id.clone(),
            reasoning_effort: fastest_reasoning_effort(found),
        };
    }

    let safe_effort = if requested.to_ascii_lowercase().starts_with("gpt-5.6") {
        "none"
    } else {
        "low"
    };
    ResolvedModelSpec {
        model: requested.to_owned(),
        reasoning_effort: safe_effort.to_owned(),
    }
}

pub fn resolve_active_model(state: &AppState) -> ResolvedModelSpec {
    let configured = state
        .settings
        .lock()
        .map(|settings| settings.model.clone())
        .unwrap_or_else(|_| DEFAULT_MODEL.to_owned());

    if let Ok(guard) = state.model_catalog.lock()
        && let Some(cached) = guard.as_ref()
    {
        return resolve_model_from_catalog(&configured, &cached.models, cached.is_live);
    }

    resolve_model_from_catalog(&configured, &fallback_models(), false)
}

pub async fn get_or_fetch_catalog(state: &AppState, force_refresh: bool) -> ModelCatalogSnapshot {
    let configured = state
        .settings
        .lock()
        .map(|settings| settings.model.clone())
        .unwrap_or_else(|_| DEFAULT_MODEL.to_owned());

    if !force_refresh
        && let Ok(guard) = state.model_catalog.lock()
        && let Some(cached) = guard.as_ref()
        && cached.is_live
        && cached.fetched_at.elapsed() < CATALOG_TTL
    {
        let resolved = resolve_model_from_catalog(&configured, &cached.models, true);
        return ModelCatalogSnapshot {
            models: cached.models.clone(),
            source: "live".to_owned(),
            active_model: resolved.model,
        };
    }

    match fetch_live_catalog(state).await {
        Ok(models) if !models.is_empty() => {
            if let Ok(mut guard) = state.model_catalog.lock() {
                *guard = Some(CachedModelCatalog {
                    models: models.clone(),
                    is_live: true,
                    fetched_at: Instant::now(),
                });
            }
            let resolved = resolve_model_from_catalog(&configured, &models, true);
            ModelCatalogSnapshot {
                models,
                source: "live".to_owned(),
                active_model: resolved.model,
            }
        }
        Ok(_) => {
            let models = fallback_models();
            let resolved = resolve_model_from_catalog(&configured, &models, false);
            ModelCatalogSnapshot {
                models,
                source: "fallback".to_owned(),
                active_model: resolved.model,
            }
        }
        Err(error) => {
            diagnostics::record(format!("codex model catalog fetch skipped/failed: {error}"));
            if let Ok(guard) = state.model_catalog.lock()
                && let Some(cached) = guard.as_ref()
                && !cached.models.is_empty()
            {
                let resolved =
                    resolve_model_from_catalog(&configured, &cached.models, cached.is_live);
                return ModelCatalogSnapshot {
                    models: cached.models.clone(),
                    source: if cached.is_live {
                        "live".to_owned()
                    } else {
                        "fallback".to_owned()
                    },
                    active_model: resolved.model,
                };
            }
            let models = fallback_models();
            let resolved = resolve_model_from_catalog(&configured, &models, false);
            ModelCatalogSnapshot {
                models,
                source: "fallback".to_owned(),
                active_model: resolved.model,
            }
        }
    }
}

pub async fn warm_catalog(state: &AppState) {
    let _ = get_or_fetch_catalog(state, false).await;
}

#[tauri::command]
pub async fn list_models(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> Result<ModelCatalogSnapshot, String> {
    Ok(get_or_fetch_catalog(&state, refresh.unwrap_or(false)).await)
}

async fn fetch_live_catalog(state: &AppState) -> Result<Vec<CodexModelInfo>, String> {
    let client = network::build_client(state, Duration::from_secs(8), Duration::from_secs(15))?;
    let mut force_refresh_token = false;

    for attempt in 0..2 {
        let token = oauth::valid_token(state, force_refresh_token).await?;
        let response = client
            .get(MODELS_URL)
            .query(&[("client_version", CLIENT_VERSION)])
            .bearer_auth(&token.access_token)
            .header("chatgpt-account-id", &token.account_id)
            .header("originator", "gloss")
            .header(header::USER_AGENT, USER_AGENT)
            .header(header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|error| format!("Could not reach Codex model catalog: {error}"))?;

        if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
            force_refresh_token = true;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!(
                "Codex model catalog returned HTTP {}",
                response.status().as_u16()
            ));
        }

        let payload: Value = response
            .json()
            .await
            .map_err(|error| format!("Could not decode Codex model catalog: {error}"))?;
        let parsed = parse_codex_models(&payload);
        diagnostics::record(format!(
            "codex model catalog loaded count={}",
            parsed.len()
        ));
        return Ok(parsed);
    }

    Err("Could not authorize Codex model catalog request.".to_owned())
}

fn first_text(row: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(text) = row.get(*key).and_then(Value::as_str) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn extract_text_list(value: Option<&Value>, object_keys: &[&str]) -> Vec<String> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let text = if let Some(raw) = item.as_str() {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        } else if let Some(obj) = item.as_object() {
            first_text(obj, object_keys)
        } else {
            None
        };
        if let Some(text) = text
            && !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&text))
        {
            out.push(text);
        }
    }
    out
}

fn detect_ultrafast(row: &serde_json::Map<String, Value>, fallback: Option<&CodexModelInfo>) -> bool {
    let mut saw_tier_field = false;
    for key in ["service_tiers", "additional_speed_tiers"] {
        if row.get(key).is_some_and(Value::is_array) {
            saw_tier_field = true;
            let tiers = extract_text_list(row.get(key), &["id", "value", "tier"]);
            if tiers
                .iter()
                .any(|tier| tier.eq_ignore_ascii_case("ultrafast"))
            {
                return true;
            }
        }
    }
    if saw_tier_field {
        false
    } else {
        fallback.is_some_and(|item| item.supports_ultrafast)
    }
}

pub fn parse_codex_models(payload: &Value) -> Vec<CodexModelInfo> {
    let Some(rows) = payload.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    let fallbacks: HashMap<String, CodexModelInfo> = fallback_models()
        .into_iter()
        .map(|item| (item.id.to_ascii_lowercase(), item))
        .collect();

    let mut seen = HashSet::new();
    let mut parsed: Vec<(i64, usize, CodexModelInfo)> = Vec::new();

    for (index, item) in rows.iter().enumerate() {
        let Some(row) = item.as_object() else {
            continue;
        };
        let Some(wire_id) = first_text(row, &["slug", "id"]) else {
            continue;
        };
        if let Some(visibility) = row.get("visibility").and_then(Value::as_str)
            && matches!(visibility, "hide" | "none")
        {
            continue;
        }
        let lower_id = wire_id.to_ascii_lowercase();
        if !seen.insert(lower_id.clone()) {
            continue;
        }

        let fallback = fallbacks.get(&lower_id);
        let priority = row
            .get("priority")
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX);
        let label = first_text(row, &["display_name", "name"])
            .or_else(|| fallback.map(|item| item.label.clone()))
            .unwrap_or_else(|| wire_id.clone());
        let description = first_text(row, &["description"])
            .or_else(|| fallback.map(|item| item.description.clone()))
            .unwrap_or_default();
        let mut reasoning_efforts = extract_text_list(
            row.get("supported_reasoning_levels"),
            &["effort", "value", "id"],
        );
        if reasoning_efforts.is_empty()
            && let Some(item) = fallback
        {
            reasoning_efforts = item.reasoning_efforts.clone();
        }
        let default_effort = first_text(row, &["default_reasoning_level", "default_reasoning_effort"])
            .or_else(|| fallback.and_then(|item| item.default_effort.clone()));
        let supports_ultrafast = detect_ultrafast(row, fallback);

        parsed.push((
            priority,
            index,
            CodexModelInfo {
                id: wire_id,
                label,
                description,
                reasoning_efforts,
                default_effort,
                supports_ultrafast,
            },
        ));
    }

    parsed.sort_by_key(|(priority, index, _)| (*priority, *index));
    parsed.into_iter().map(|(_, _, model)| model).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_catalog_respecting_visibility_priority_and_efforts() {
        let payload = json!({
            "models": [
                {
                    "slug": "gpt-6.3-astra",
                    "display_name": "GPT-6.3 Astra",
                    "description": "Frontier model",
                    "priority": 2,
                    "supported_reasoning_levels": [{"effort": "low"}, {"effort": "high"}],
                    "default_reasoning_level": "medium"
                },
                {
                    "slug": "hidden-internal",
                    "visibility": "hide",
                    "priority": 0
                },
                {
                    "slug": "gpt-6.2-sol",
                    "display_name": "GPT-6.2 Sol",
                    "priority": 1,
                    "supported_reasoning_levels": [{"effort": "none"}, {"effort": "low"}],
                    "additional_speed_tiers": ["ultrafast"]
                }
            ]
        });

        let models = parse_codex_models(&payload);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "gpt-6.2-sol");
        assert!(models[0].supports_ultrafast);
        assert_eq!(fastest_reasoning_effort(&models[0]), "none");
        assert_eq!(models[1].id, "gpt-6.3-astra");
        assert_eq!(fastest_reasoning_effort(&models[1]), "low");
    }

    #[test]
    fn resolves_default_model_against_live_catalog_without_404() {
        let live = vec![CodexModelInfo {
            id: "gpt-6-luna".to_owned(),
            label: "GPT-6 Luna".to_owned(),
            description: String::new(),
            reasoning_efforts: vec!["low".to_owned(), "medium".to_owned()],
            default_effort: Some("low".to_owned()),
            supports_ultrafast: false,
        }];
        let resolved = resolve_model_from_catalog(DEFAULT_MODEL, &live, true);
        assert_eq!(resolved.model, "gpt-6-luna");
        assert_eq!(resolved.reasoning_effort, "low");
    }
}
