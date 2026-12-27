//! The models the inference server serves: `GET {inference_base}/models`.
//!
//! The body is an OpenAI list, `{"data":[{id, ...}]}`, where every entry
//! carries the model's data: `display_name`, `mode`, `context_window`,
//! `max_output_tokens` and its `supports_*` flags. Only the fields listed in
//! [`ServedModel`] are read; every other key is ignored. A value of the
//! wrong type, zero or negative reads as unknown, so one bad value costs
//! only that value, never the list.

use std::time::Duration;

use serde_json::Value;

use crate::chat::{CONNECT_TIMEOUT_SECS, ErrorKind, classify_chat_status, classify_transport};

/// One served model as the server describes it. `None` means the server
/// does not give the value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServedModel {
    pub id: String,
    pub display_name: Option<String>,
    /// What the model does: `chat`, `image_generation`, `video_generation`...
    pub mode: Option<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub supports_vision: Option<bool>,
    pub supports_audio_input: Option<bool>,
    pub supports_function_calling: Option<bool>,
    pub supports_tool_choice: Option<bool>,
    pub supports_reasoning: Option<bool>,
    pub supports_response_schema: Option<bool>,
    pub reasoning_effort_levels: Option<Vec<String>>,
}

fn positive(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|n| *n > 0)
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn flag(entry: &Value, key: &str) -> Option<bool> {
    entry.get(key).and_then(Value::as_bool)
}

/// A list of non-empty strings; anything else reads as unknown.
fn levels(value: Option<&Value>) -> Option<Vec<String>> {
    let list = value?.as_array()?;
    let levels: Option<Vec<String>> = list.iter().map(|level| text(Some(level))).collect();
    levels.filter(|levels| !levels.is_empty())
}

fn parse_entry(entry: &Value) -> Option<ServedModel> {
    Some(ServedModel {
        id: text(entry.get("id"))?,
        display_name: text(entry.get("display_name")),
        mode: text(entry.get("mode")),
        context_window: positive(entry.get("context_window")),
        max_output_tokens: positive(entry.get("max_output_tokens")),
        supports_vision: flag(entry, "supports_vision"),
        supports_audio_input: flag(entry, "supports_audio_input"),
        supports_function_calling: flag(entry, "supports_function_calling"),
        supports_tool_choice: flag(entry, "supports_tool_choice"),
        supports_reasoning: flag(entry, "supports_reasoning"),
        supports_response_schema: flag(entry, "supports_response_schema"),
        reasoning_effort_levels: levels(entry.get("reasoning_effort_levels")),
    })
}

/// Parse a `GET /v1/models` body. A body that is not a `{"data":[...]}`
/// object is a protocol error; entries without an id are skipped.
pub fn parse_served_models(body: &str) -> Result<Vec<ServedModel>, ErrorKind> {
    let value: Value = serde_json::from_str(body).map_err(|_| ErrorKind::Protocol)?;
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or(ErrorKind::Protocol)?;
    Ok(data.iter().filter_map(parse_entry).collect())
}

/// `GET {base}/models` with `key` as the Bearer, parsed.
pub async fn fetch_served(base: &str, key: &str) -> Result<Vec<ServedModel>, ErrorKind> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .build()
        .map_err(|_| ErrorKind::Protocol)?;
    let response = client
        .get(format!("{base}/models"))
        .bearer_auth(key)
        .send()
        .await
        .map_err(|err| classify_transport(err.is_timeout()))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(classify_chat_status(status));
    }
    let body = response
        .text()
        .await
        .map_err(|err| classify_transport(err.is_timeout()))?;
    parse_served_models(&body)
}
