//! The failure breaker of summary preparation. A preparation fails when it
//! settles without a stored summary for any reason other than the
//! conversation changing under it ("stale"): no answer, a refusal, or an
//! empty, cut, malformed or too small answer. After [`FAILURES_TO_WAIT`]
//! failures in a row, with the same model and no edit or invalidation in
//! between, the next preparation waits until the conversation grows by
//! [`HYSTERESIS_PERCENT`] of the usable window over its size at the last
//! failure. A stored summary, an invalidation or another model starts the
//! count again. The count lives in memory: a restart lets the next reply
//! try once more.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use super::reaches;
use super::summarize::HYSTERESIS_PERCENT;

/// Failures in a row after which the next preparation waits for growth.
pub const FAILURES_TO_WAIT: u32 = 2;

/// One preparation: the conversation of a data folder, the model that
/// summarizes it and the conversation's invalidation count when planned.
pub struct Attempt<'a> {
    pub dir: &'a Path,
    pub conversation_id: i64,
    pub model: &'a str,
    pub invalidations: u64,
}

/// Failures in a row of one conversation.
struct Failures {
    count: u32,
    /// Request tokens, without any summary, at the last failure.
    at: u64,
    model: String,
    invalidations: u64,
}

static FAILURES: LazyLock<Mutex<HashMap<(PathBuf, i64), Failures>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(attempt: &Attempt<'_>) -> (PathBuf, i64) {
    (attempt.dir.to_path_buf(), attempt.conversation_id)
}

impl Failures {
    fn counts_for(&self, attempt: &Attempt<'_>) -> bool {
        self.model == attempt.model && self.invalidations == attempt.invalidations
    }
}

/// Whether a conversation of `full` request tokens may prepare now in a
/// usable window of `window` tokens.
pub fn allows(attempt: &Attempt<'_>, full: u64, window: u64) -> bool {
    let Ok(failures) = FAILURES.lock() else {
        return true;
    };
    failures.get(&key(attempt)).is_none_or(|failures| {
        !failures.counts_for(attempt)
            || failures.count < FAILURES_TO_WAIT
            || reaches(full.saturating_sub(failures.at), window, HYSTERESIS_PERCENT)
    })
}

/// Count a failed preparation of a conversation of `full` request tokens.
pub fn failed(attempt: &Attempt<'_>, full: u64) {
    let Ok(mut failures) = FAILURES.lock() else {
        return;
    };
    let entry = failures.entry(key(attempt)).or_insert(Failures {
        count: 0,
        at: full,
        model: attempt.model.to_string(),
        invalidations: attempt.invalidations,
    });
    if !entry.counts_for(attempt) {
        entry.count = 0;
        entry.model = attempt.model.to_string();
        entry.invalidations = attempt.invalidations;
    }
    entry.count = entry.count.saturating_add(1);
    entry.at = full;
}

/// A summary was stored: the count starts again.
pub fn succeeded(attempt: &Attempt<'_>) {
    if let Ok(mut failures) = FAILURES.lock() {
        failures.remove(&key(attempt));
    }
}
