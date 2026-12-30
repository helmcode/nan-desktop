//! Older attachments in long conversations. Past [`boundary::TRIM_AT_PERCENT`]
//! of the usable window, documents in messages before the literal tail
//! travel as short references the model reads back with
//! [`read_attachment`], and older images travel as their text stand-in.
//! The point where this starts only moves forward, so the request prefix
//! stays the same between turns.
//!
//! Older messages in long conversations. A completed reply past
//! [`summarize::PREPARE_AT_PERCENT`] prepares a summary in the background
//! ([`summarize`]); past [`project::APPLY_AT_PERCENT`] it stands in for the
//! messages it covers ([`project`]). It is kept in [`store`], synced with
//! the conversation ([`sync`]) and never shown.

pub mod attachments;
pub mod boundary;
pub mod breaker;
pub mod project;
pub mod prompt;
pub mod read_attachment;
pub mod store;
pub mod summarize;
pub mod sync;

use std::cmp::Ordering;

use crate::chat_store::ChatMessageRow;

/// How `tokens` compare with `percent` of `window`.
fn against(tokens: u64, window: u64, percent: u64) -> Ordering {
    (u128::from(tokens) * 100).cmp(&(u128::from(window) * u128::from(percent)))
}

/// Whether `tokens` reach `percent` of `window`: at it or past it.
pub fn reaches(tokens: u64, window: u64, percent: u64) -> bool {
    against(tokens, window, percent).is_ge()
}

/// Whether `tokens` go strictly past `percent` of `window`.
pub fn exceeds(tokens: u64, window: u64, percent: u64) -> bool {
    against(tokens, window, percent).is_gt()
}

/// `part` as a percentage of `window`, rounded down.
pub fn percent(part: u64, window: u64) -> u64 {
    if window == 0 {
        return 0;
    }
    u64::try_from(u128::from(part) * 100 / u128::from(window)).unwrap_or(u64::MAX)
}

/// Position in `rows` of the `n`-th newest user message, counting the
/// newest as the first. `None` when there are fewer, or when `n` is zero.
pub fn nth_newest_user(rows: &[ChatMessageRow], n: usize) -> Option<usize> {
    rows.iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| row.role == "user")
        .nth(n.checked_sub(1)?)
        .map(|(index, _)| index)
}

#[cfg(test)]
mod summary_tests;
#[cfg(test)]
mod tests;
