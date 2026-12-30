//! Document references and the projection of older attachments in request history.

use std::collections::HashSet;

use crate::attachments::{AttachmentRecord, TRUNCATED_NOTE, document_block, image_stand_in};
use crate::chat_store::ChatMessageRow;
use crate::context::estimate;

/// Documents before the boundary that still travel whole, newest first.
pub const REATTACH_MAX: usize = 5;
/// Largest estimated size, in tokens, of a document that travels whole.
pub const REATTACH_MAX_TOKENS: usize = 5_000;
/// The fixed end of every reference line.
pub const REFERENCE_END: &str = "Call read_attachment to read it.]";
const SYNC_END: &str =
    "for availability. The text is only stored on the device where the user attached it.]";
pub(super) const SYNC_PREFIX: &str = "synced-";

/// The final paragraph produced by `sync_content` contains only file and image markers.
pub(crate) fn has_file_marker(content: &str) -> bool {
    let markers = content
        .rsplit_once("\n\n")
        .map_or(content, |(_, tail)| tail);
    let mut file = false;
    for line in markers.lines() {
        let Some(marker) = line.strip_suffix(']') else {
            return false;
        };
        if marker
            .strip_prefix("[Attached file: ")
            .is_some_and(|name| !name.is_empty())
        {
            file = true;
        } else if !marker.starts_with("[Image: ") {
            return false;
        }
    }
    file
}

/// Synced documents share a message-local availability reference. Their ids never travel.
pub(super) fn explain_synced_documents(rows: &mut [ChatMessageRow]) {
    for row in rows {
        if row.synced_document {
            row.content.push_str(&format!(
                "\n[Synced documents above. Call read_attachment with id \"{SYNC_PREFIX}{}\" {SYNC_END}",
                row.id
            ));
        }
    }
}

fn referenced_chars(record: &AttachmentRecord) -> Option<usize> {
    let text = record.text.as_deref()?;
    let chars = text.chars().count();
    (super::read_attachment::is_large(record, chars) && !text.trim().is_empty()).then_some(chars)
}

/// Large documents travel by id even on the first turn.
pub(crate) fn history_document(record: &AttachmentRecord) -> String {
    let Some(chars) = referenced_chars(record) else {
        return document_block(record);
    };
    let size = record.pdf_pages.as_ref().map_or_else(
        || format!("{} characters", thousands(chars)),
        |pages| format!("{} pages", pages.count),
    );
    let reference = format!(
        "[Document \"{}\" ({size}), id {}. Use read_attachment to read it or delegate a \
         focused question to the explore subagent with this id.]",
        record.name, record.id
    );
    if record.truncated {
        format!("{reference}\n{TRUNCATED_NOTE}")
    } else {
        reference
    }
}

/// The line that stands in for a document the request no longer carries.
pub fn reference(record: &AttachmentRecord) -> String {
    let chars = record
        .text
        .as_deref()
        .map_or(0, |text| text.chars().count());
    format!(
        "[Document \"{}\" ({} characters), id {}, attached by the user earlier. {REFERENCE_END}",
        record.name,
        thousands(chars),
        record.id
    )
}

/// Whether a user message carries at least one reference line.
pub fn has_reference(row: &ChatMessageRow) -> bool {
    row.role == "user" && (row.content.contains(REFERENCE_END) || row.content.ends_with(SYNC_END))
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn small(record: &AttachmentRecord) -> bool {
    referenced_chars(record).is_none()
        && estimate::tokens(document_block(record).chars().count()) <= REATTACH_MAX_TOKENS
}

/// `(message id, attachment id)` of the documents in the prefix that
/// travel whole: the [`REATTACH_MAX`] newest small ones. A large document
/// never counts toward them.
pub(super) fn reattached(rows: &[ChatMessageRow]) -> HashSet<(i64, &str)> {
    rows.iter()
        .rev()
        .filter(|row| row.role == "user")
        .flat_map(|row| {
            row.attachments
                .iter()
                .rev()
                .filter(|record| !record.kind.is_image() && small(record))
                .map(move |record| (row.id, record.id.as_str()))
        })
        .take(REATTACH_MAX)
        .collect()
}

/// `rows` as the request sees them with the boundary at `before`. In user
/// messages older than `before`, images travel as stand-ins and documents
/// outside the reattached set travel as references in their original
/// positions. `None` keeps every row as stored.
pub fn project(rows: &[ChatMessageRow], before: Option<i64>) -> Vec<ChatMessageRow> {
    let mut projected = rows.to_vec();
    if let Some(end) = before.and_then(|id| rows.iter().position(|row| row.id == id)) {
        let keep = reattached(&rows[..end]);
        for row in &mut projected[..end] {
            if row.role == "user" && !row.attachments.is_empty() {
                project_attachments(row, &keep);
            }
        }
    }
    projected
}

fn project_attachments(row: &mut ChatMessageRow, keep: &HashSet<(i64, &str)>) {
    let is_reference = |record: &AttachmentRecord| {
        !record.kind.is_image() && !keep.contains(&(row.id, record.id.as_str()))
    };
    // user_content appends the remaining attachments after the message text.
    // Render through the last reference here to keep that prefix in order.
    if let Some(last) = row.attachments.iter().rposition(is_reference) {
        let mut previous_reference = false;
        for record in row.attachments.drain(..=last) {
            let referenced = is_reference(&record);
            let block = if referenced {
                reference(&record)
            } else if record.kind.is_image() {
                image_stand_in(&record)
            } else {
                document_block(&record)
            };
            if previous_reference && referenced {
                row.content.push('\n');
            } else if !row.content.trim().is_empty() {
                row.content.push_str("\n\n");
            }
            row.content.push_str(&block);
            previous_reference = referenced;
        }
    }
    for record in &mut row.attachments {
        if record.kind.is_image() {
            record.vision_rejected = true;
        }
    }
}
