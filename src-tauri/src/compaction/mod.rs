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
pub mod project;
pub mod prompt;
pub mod read_attachment;
pub mod store;
pub mod summarize;
pub mod sync;

#[cfg(test)]
mod summary_tests;
#[cfg(test)]
mod tests;
