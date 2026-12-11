//! The chat-model catalog: the one place the app learns what each chat
//! model is and can do.
//!
//! Two sources, each with its own part:
//! - The inference server's `GET /v1/models` ([`served`]) describes every
//!   model: name, mode, context window, output limit and capabilities.
//!   [`models_list`] reads it and keeps it here.
//! - `src-tauri/chat-models.json`, embedded at compile time, holds only what
//!   the server does not know: which models the picker offers (headliner
//!   first), their place on the intelligence slider, the vision fallback,
//!   and whether each model sees images until the server has answered.
//!
//! Every other module reads models through [`catalog`].

pub mod served;

use std::sync::{Arc, OnceLock, RwLock};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::chat::{DEFAULT_MODEL, ErrorKind, inference_base, read_profile_key};
use crate::profile;
use served::ServedModel;

/// The embedded allowlist. Edit that file, not this code.
const CHAT_MODELS_JSON: &str = include_str!("../../chat-models.json");

/// What the app knows about one chat model. `None` means unknown: the
/// server has not answered yet or does not give the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: Option<String>,
    pub mode: Option<String>,
    /// Position on the intelligence slider: lower is faster, higher smarter.
    pub intelligence: Option<u32>,
    /// Whether the model accepts image content parts.
    pub vision: bool,
    pub audio_input: Option<bool>,
    pub function_calling: Option<bool>,
    pub tool_choice: Option<bool>,
    pub reasoning: Option<bool>,
    pub response_schema: Option<bool>,
    pub reasoning_effort_levels: Option<Vec<String>>,
    /// The whole window in tokens, input and output together.
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
}

impl ModelInfo {
    fn listed(id: String, intelligence: Option<u32>, vision: bool) -> Self {
        Self {
            id,
            display_name: None,
            mode: None,
            intelligence,
            vision,
            audio_input: None,
            function_calling: None,
            tool_choice: None,
            reasoning: None,
            response_schema: None,
            reasoning_effort_levels: None,
            context_window: None,
            max_output_tokens: None,
        }
    }

    /// The server's values on top: where it gives one, it wins.
    fn merge(&mut self, served: &ServedModel) {
        let served = served.clone();
        self.display_name = served.display_name.or(self.display_name.take());
        self.mode = served.mode.or(self.mode.take());
        self.vision = served.supports_vision.unwrap_or(self.vision);
        self.audio_input = served.supports_audio_input.or(self.audio_input);
        self.function_calling = served.supports_function_calling.or(self.function_calling);
        self.tool_choice = served.supports_tool_choice.or(self.tool_choice);
        self.reasoning = served.supports_reasoning.or(self.reasoning);
        self.response_schema = served.supports_response_schema.or(self.response_schema);
        self.reasoning_effort_levels = served
            .reasoning_effort_levels
            .or(self.reasoning_effort_levels.take());
        self.context_window = served.context_window.or(self.context_window);
        self.max_output_tokens = served.max_output_tokens.or(self.max_output_tokens);
    }
}

/// The allowlisted chat models, headliner first, with their data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCatalog {
    pub headliner: String,
    pub models: Vec<ModelInfo>,
    /// Where a turn with images goes when the selected model is text-only.
    /// Always a listed model with `vision`; `None` means no routing.
    pub vision_fallback: Option<String>,
}

impl ModelCatalog {
    fn fallback() -> Self {
        Self {
            headliner: DEFAULT_MODEL.to_string(),
            models: vec![ModelInfo::listed(DEFAULT_MODEL.to_string(), None, false)],
            vision_fallback: None,
        }
    }

    pub fn get(&self, id: &str) -> Option<&ModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// Whether `id` accepts image content parts (exact id match).
    pub fn is_vision(&self, id: &str) -> bool {
        self.get(id).is_some_and(|m| m.vision)
    }
}

// ---------------------------------------------------------------------------
// The embedded file
// ---------------------------------------------------------------------------

/// An optional field: missing or `null` is `Ok(None)`; a value `read`
/// rejects is `Err`, which makes the whole file invalid.
fn optional<T>(
    entry: &Value,
    key: &str,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, ()> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => read(value).map(Some).ok_or(()),
    }
}

fn non_empty(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn parse_model(entry: &Value) -> Result<ModelInfo, ()> {
    let id = entry.get("id").and_then(non_empty).ok_or(())?;
    let intelligence = optional(entry, "intelligence", |v| {
        v.as_u64().and_then(|n| u32::try_from(n).ok())
    })?;
    let vision = optional(entry, "vision", Value::as_bool)?.unwrap_or(false);
    Ok(ModelInfo::listed(id, intelligence, vision))
}

/// Parse a `chat-models.json` body. `None` when anything in it is malformed:
/// a broken file is never read as a guess. The headliner must be listed and
/// goes first; a repeated id keeps its first entry.
pub fn parse_catalog(json: &str) -> Option<ModelCatalog> {
    let value: Value = serde_json::from_str(json).ok()?;
    let headliner = value.get("headliner").and_then(non_empty)?;
    let mut models: Vec<ModelInfo> = Vec::new();
    for entry in value.get("models")?.as_array()? {
        let model = parse_model(entry).ok()?;
        if !models.iter().any(|m| m.id == model.id) {
            models.push(model);
        }
    }
    let at = models.iter().position(|m| m.id == headliner)?;
    let first = models.remove(at);
    models.insert(0, first);
    let vision_fallback = match value.get("vision_fallback") {
        None | Some(Value::Null) => None,
        Some(id) => {
            let id = id.as_str()?.trim();
            models.iter().find(|m| m.id == id && m.vision)?;
            Some(id.to_string())
        }
    };
    Some(ModelCatalog {
        headliner,
        models,
        vision_fallback,
    })
}

fn catalog_or_fallback(json: &str) -> ModelCatalog {
    parse_catalog(json).unwrap_or_else(ModelCatalog::fallback)
}

/// The embedded file, parsed once.
pub fn embedded() -> &'static ModelCatalog {
    static EMBEDDED: OnceLock<ModelCatalog> = OnceLock::new();
    EMBEDDED.get_or_init(|| catalog_or_fallback(CHAT_MODELS_JSON))
}

// ---------------------------------------------------------------------------
// The served data
// ---------------------------------------------------------------------------

/// `base` with the server's data on each listed model. Served models the
/// file does not list are ignored. A vision fallback the server says cannot
/// see images is dropped.
pub fn with_served(base: &ModelCatalog, served: &[ServedModel]) -> ModelCatalog {
    let mut merged = base.clone();
    for model in &mut merged.models {
        if let Some(known) = served.iter().find(|s| s.id == model.id) {
            model.merge(known);
        }
    }
    if let Some(fallback) = merged.vision_fallback.clone()
        && !merged.is_vision(&fallback)
    {
        merged.vision_fallback = None;
    }
    merged
}

/// The allowlisted ids among `served`, in the catalog's order (headliner
/// first). Exact match only; no match is an empty list, never an error.
pub fn filter_served(served: &[ServedModel], catalog: &ModelCatalog) -> Vec<String> {
    catalog
        .models
        .iter()
        .filter(|m| served.iter().any(|s| s.id == m.id))
        .map(|m| m.id.clone())
        .collect()
}

/// The current catalog, shared by every reader. Readers get a snapshot
/// that a later update does not change.
pub struct CatalogStore(RwLock<Arc<ModelCatalog>>);

impl CatalogStore {
    pub fn new(catalog: ModelCatalog) -> Self {
        Self(RwLock::new(Arc::new(catalog)))
    }

    pub fn get(&self) -> Arc<ModelCatalog> {
        match self.0.read() {
            Ok(current) => Arc::clone(&current),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    pub fn set(&self, catalog: ModelCatalog) {
        let next = Arc::new(catalog);
        match self.0.write() {
            Ok(mut current) => *current = next,
            Err(poisoned) => *poisoned.into_inner() = next,
        }
    }
}

fn store() -> &'static CatalogStore {
    static STORE: OnceLock<CatalogStore> = OnceLock::new();
    STORE.get_or_init(|| CatalogStore::new(embedded().clone()))
}

/// The catalog every module reads: the embedded file plus, once
/// [`models_list`] has run, the server's data.
pub fn catalog() -> Arc<ModelCatalog> {
    store().get()
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn active_profile(app: &AppHandle) -> Result<String, ErrorKind> {
    let dir = app.path().app_data_dir().map_err(|_| ErrorKind::Protocol)?;
    let store = profile::load_or_seed(&dir).map_err(|_| ErrorKind::Protocol)?;
    store.active_profile.ok_or(ErrorKind::MissingKey)
}

/// The chat models the active profile can use: `GET {inference_base}/models`
/// with the vault-stored Bearer. Keeps the served data in the catalog and
/// returns the allowlisted ids, headliner first. The renderer receives
/// model ids only, never the key or a URL (S4).
#[tauri::command]
pub async fn models_list(app: AppHandle) -> Result<Vec<String>, ErrorKind> {
    let active = active_profile(&app)?;
    let key = read_profile_key(&active)?;
    let base = inference_base(&active).ok_or(ErrorKind::Protocol)?;
    let served = served::fetch_served(&base, &key).await?;
    store().set(with_served(embedded(), &served));
    Ok(filter_served(&served, embedded()))
}

/// The allowlisted models with what the app knows about each one. Holds
/// the server's data once `models_list` has run.
#[tauri::command]
pub async fn models_catalog() -> Vec<ModelInfo> {
    catalog().models.clone()
}

#[cfg(test)]
mod tests;
