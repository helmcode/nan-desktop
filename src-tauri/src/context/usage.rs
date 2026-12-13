use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

use super::estimate::tokens;
use crate::{models, profile};

/// Routes that receive `stream_options.include_usage`. A route that rejects
/// the option is retried without it and then skipped for the process.
const USAGE_ROUTES: &[(&str, &str)] = &[
    (profile::NAN_ID, "deepseek-v4-flash"),
    (profile::NAN_ID, "glm5.3"),
    (profile::NAN_ID, "glm5.3-flash"),
    (profile::HELMCODE_ID, "deepseek-v4-flash"),
    (profile::HELMCODE_ID, "glm5.3"),
    (profile::HELMCODE_ID, "glm5.3-flash"),
];

static REJECTED: LazyLock<Mutex<Vec<u64>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn supported(profile: &str, model: &str) -> bool {
    USAGE_ROUTES.contains(&(profile, model)) && !rejected(profile, model)
}

/// An unreadable list counts as rejected, so the option is never sent blind.
pub fn rejected(profile: &str, model: &str) -> bool {
    REJECTED
        .lock()
        .map_or(true, |list| list.contains(&fingerprint((profile, model))))
}

pub fn reject(profile: &str, model: &str) {
    let key = fingerprint((profile, model));
    if let Ok(mut list) = REJECTED.lock()
        && !list.contains(&key)
    {
        list.push(key);
    }
}

pub fn useful_window(catalog: &models::ModelCatalog, model: &str) -> Option<u64> {
    let info = catalog.get(model)?;
    let output = info.max_output_tokens.filter(|&n| n > 0)?;
    info.context_window?.checked_sub(output).filter(|&n| n > 0)
}

pub fn prompt_tokens(data: &str) -> Option<u64> {
    if !data.contains("prompt_tokens") {
        return None;
    }
    let chunk: Value = serde_json::from_str(data).ok()?;
    chunk
        .get("usage")?
        .get("prompt_tokens")?
        .as_u64()
        .filter(|&n| n > 0)
}

fn fingerprint(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

#[derive(Clone, Copy)]
struct Sample {
    count: usize,
    prefix: u64,
    actual: u64,
}

const CAPACITY: usize = 256;
static SAMPLES: LazyLock<Mutex<VecDeque<(u64, Sample)>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

pub struct Meter {
    scope: u64,
    pub profile: String,
    pub model: String,
    pub window: Option<u64>,
    last: Option<Sample>,
    pending: Option<Sample>,
}

impl Meter {
    /// Child runs have their own prompt and no conversation usage sample.
    pub fn standalone(model: String) -> Self {
        Self {
            scope: 0,
            profile: String::new(),
            window: useful_window(&models::catalog(), &model),
            model,
            last: None,
            pending: None,
        }
    }

    pub fn new(dir: &Path, profile: &str, conversation: i64, model: &str) -> Self {
        let scope = fingerprint((dir, profile, conversation, model));
        let last = SAMPLES.lock().ok().and_then(|cache| {
            cache
                .iter()
                .find(|(key, _)| *key == scope)
                .map(|(_, sample)| *sample)
        });
        Self {
            scope,
            profile: profile.to_owned(),
            model: model.to_owned(),
            window: useful_window(&models::catalog(), model),
            last,
            pending: None,
        }
    }

    /// The caller passes the final wire body after media filtering.
    pub fn measure(&mut self, body: &Value) -> u64 {
        let messages = body["messages"].as_array().map_or(&[][..], Vec::as_slice);
        let tools = body["tools"].as_array().map_or(&[][..], Vec::as_slice);
        let prefix = fingerprint((messages, tools));
        self.pending = Some(Sample {
            count: messages.len(),
            prefix,
            actual: 0,
        });
        self.calibrated(messages, tools)
            .unwrap_or_else(|| request(messages, tools))
    }

    fn calibrated(&self, messages: &[Value], tools: &[Value]) -> Option<u64> {
        let last = self.last?;
        let previous = messages.get(..last.count)?;
        (last.prefix == fingerprint((previous, tools))).then(|| {
            last.actual
                .saturating_add(request(&messages[last.count..], &[]))
        })
    }

    pub fn finish(&mut self, actual: Option<u64>) {
        let (Some(mut sample), Some(actual)) = (self.pending.take(), actual) else {
            return;
        };
        sample.actual = actual;
        self.last = Some(sample);
        if self.profile.is_empty() {
            return;
        }
        if let Ok(mut cache) = SAMPLES.lock() {
            cache.retain(|(key, _)| *key != self.scope);
            if cache.len() >= CAPACITY {
                cache.pop_front();
            }
            cache.push_back((self.scope, sample));
        }
    }
}

pub const IMAGE_TOKENS: u64 = 768;

fn json_tokens(value: &Value) -> u64 {
    tokens(value.to_string().chars().count()) as u64
}

pub fn message(value: &Value) -> u64 {
    let Some(parts) = value["content"].as_array() else {
        return json_tokens(value);
    };
    // Only the text parts and a fixed cost per image enter the estimate.
    let mut total = json_tokens(&value["role"]);
    for part in parts {
        total += match part["type"].as_str() {
            Some("image_url" | "image") => IMAGE_TOKENS,
            _ => json_tokens(part),
        };
    }
    total
}

pub fn request(messages: &[Value], tools: &[Value]) -> u64 {
    messages
        .iter()
        .map(message)
        .chain(tools.iter().map(json_tokens))
        .sum()
}
