use serde_json::Value;
use std::time::Duration;

const LIMIT: usize = 16 * 1024;

pub async fn read(mut response: reqwest::Response) -> bool {
    let collect = async {
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > LIMIT - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        Some(matches(std::str::from_utf8(&bytes).ok()?))
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(2), collect).await,
        Ok(Some(true))
    )
}

/// Codes and types that name a context overflow, compared whole.
const CODES: &[&str] = &[
    "context_length_exceeded",
    "context_window_exceeded",
    "exceed_context_size_error",
];

/// A code, type or param naming another cause takes precedence over
/// both an explicit overflow code and the message text.
const OTHER_CAUSES: &[&str] = &[
    "tool",
    "function",
    "image",
    "vision",
    "schema",
    "json",
    "param",
    "stream_options",
    "unsupported",
];

/// A message must start with the first text and contain the second after it.
const PHRASES: &[(&str, &str)] = &[
    ("this model's maximum context length is ", " tokens"),
    ("the input (", " is longer than the model's context length"),
    (
        "requested token count exceeds the model's maximum context length",
        "",
    ),
    ("the request exceeds the available context size", ""),
    ("prompt is too long", ""),
    ("context length exceeded", ""),
    ("context window exceeded", ""),
];

pub fn matches(body: &str) -> bool {
    let body = body.trim();
    let text = match serde_json::from_str::<Value>(body) {
        Ok(root) => {
            let error = root.get("error").unwrap_or(&root);
            let labels: Vec<String> = ["code", "type", "param"]
                .iter()
                .filter_map(|key| error.get(*key)?.as_str())
                .map(str::to_ascii_lowercase)
                .collect();
            if labels
                .iter()
                .any(|label| OTHER_CAUSES.iter().any(|cause| label.contains(cause)))
            {
                return false;
            }
            if labels.iter().any(|label| CODES.contains(&label.as_str())) {
                return true;
            }
            error
                .as_str()
                .or_else(|| error.get("message")?.as_str())
                .or_else(|| error.get("detail")?.as_str())
                .unwrap_or_default()
                .to_owned()
        }
        Err(_) if body.starts_with(['{', '[', '"', '<']) => return false,
        Err(_) => body.to_owned(),
    };
    let text = text.trim().to_ascii_lowercase();
    CODES.contains(&text.as_str())
        || PHRASES.iter().any(|(start, then)| {
            text.strip_prefix(start)
                .is_some_and(|rest| rest.contains(then))
        })
}
