use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Most bytes of tool output one reply keeps for `read_tool_output`.
const MAX_STORED_BYTES: usize = 128 * 1024 * 1024;

/// The first half of a v4 UUID has 60 random bits and a fixed display width.
pub(super) const ID_CHARS: usize = "out_".len() + 16;

pub(super) struct Stored {
    pub(super) text: String,
    pub(super) web: bool,
    pub(super) notice: &'static str,
}

/// Owned by one reply. Random ids keep replayed references from aliasing new results.
pub(super) struct OutputStore {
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

    /// Reuse an id for identical text, origin and capture notice.
    /// Return `None` when the text does not fit the byte limit.
    pub(super) fn insert_with_notice(
        &mut self,
        text: &str,
        web: bool,
        notice: &'static str,
    ) -> Option<String> {
        let key = hash(text);
        let same = self.by_hash.get(&key).and_then(|ids| {
            ids.iter().find(|id| {
                self.outputs.get(*id).is_some_and(|kept| {
                    kept.web == web && kept.notice == notice && kept.text == text
                })
            })
        });
        if let Some(id) = same {
            return Some(id.clone());
        }
        let bytes = self.bytes.checked_add(text.len())?;
        if bytes > self.limit {
            return None;
        }
        let id = format!("out_{:016x}", uuid::Uuid::new_v4().as_u64_pair().0);
        self.outputs.insert(
            id.clone(),
            Stored {
                text: text.to_owned(),
                web,
                notice,
            },
        );
        self.by_hash.entry(key).or_default().push(id.clone());
        self.bytes = bytes;
        Some(id)
    }

    pub(super) fn lookup(&self, id: &str) -> Option<&Stored> {
        self.outputs.get(id)
    }

    /// The output came from the in-app browser and is shown only between content markers.
    pub(super) fn is_web(&self, id: &str) -> bool {
        self.lookup(id).is_some_and(|kept| kept.web)
    }

    #[cfg(test)]
    pub(super) fn insert(&mut self, text: &str, web: bool) -> Option<String> {
        self.insert_with_notice(text, web, "")
    }

    #[cfg(test)]
    pub(super) fn get(&self, id: &str) -> Option<&str> {
        self.lookup(id).map(|kept| kept.text.as_str())
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
}
