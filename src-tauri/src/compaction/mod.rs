//! Older attachments in long conversations. Past [`boundary::TRIM_AT_PERCENT`]
//! of the usable window, documents in messages before the literal tail
//! travel as short references the model reads back with
//! [`read_attachment`], and older images travel as their text stand-in.
//! The point where this starts only moves forward, so the request prefix
//! stays the same between turns.

pub mod attachments;
pub mod boundary;
pub mod read_attachment;

#[cfg(test)]
mod tests;
