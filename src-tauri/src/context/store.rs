use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Most bytes of tool output one reply keeps for `read_tool_output`.
pub(super) const MAX_STORED_BYTES: usize = 128 * 1024 * 1024;

struct Stored {
    text: String,
    web: bool,
}

/// Owned by one reply. Random ids keep replayed references from aliasing new results.
pub(crate) struct OutputStore {
    outputs: HashMap<String, Stored>,
    by_hash: HashMap<u64, Vec<String>>,
    bytes: usize,
    limit: usize,
}

impl Default for OutputStore {
    fn default() -> Self {
        Self::with_limit(MAX_STORED_BYTES)
    }
}

fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl OutputStore {
    pub(super) fn with_limit(limit: usize) -> Self {
        Self {
            outputs: HashMap::new(),
            by_hash: HashMap::new(),
            bytes: 0,
            limit,
        }
    }

    /// `out_` and 16 hex digits of a fresh v4 UUID: 60 random bits.
    pub(super) fn new_id() -> String {
        let random: String = uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(16)
            .collect();
        format!("out_{random}")
    }

    /// Keep `text` and return its id. Text kept before with the same origin
    /// returns the earlier id. `None` when it does not fit the byte limit.
    pub(super) fn insert(&mut self, text: &str, web: bool) -> Option<String> {
        let key = hash(text);
        let same = self.by_hash.get(&key).and_then(|ids| {
            ids.iter().find(|id| {
                self.outputs
                    .get(*id)
                    .is_some_and(|kept| kept.web == web && kept.text == text)
            })
        });
        if let Some(id) = same {
            return Some(id.clone());
        }
        let bytes = self.bytes.checked_add(text.len())?;
        if bytes > self.limit {
            return None;
        }
        let id = Self::new_id();
        self.outputs.insert(
            id.clone(),
            Stored {
                text: text.to_owned(),
                web,
            },
        );
        self.by_hash.entry(key).or_default().push(id.clone());
        self.bytes = bytes;
        Some(id)
    }

    pub(super) fn get(&self, id: &str) -> Option<&str> {
        self.outputs.get(id).map(|kept| kept.text.as_str())
    }

    /// The output came from the in-app browser and is shown only between content markers.
    pub(super) fn is_web(&self, id: &str) -> bool {
        self.outputs.get(id).is_some_and(|kept| kept.web)
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
}
