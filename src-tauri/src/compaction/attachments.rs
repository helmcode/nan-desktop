//! The row-level projection of older attachments: what a user message
//! before the boundary carries in the request.

use std::collections::HashSet;

use crate::attachments::{AttachmentRecord, document_block};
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
pub(super) fn has_file_marker(content: &str) -> bool {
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

pub(super) fn has_synced_document(row: &ChatMessageRow) -> bool {
    row.role == "user" && row.attachments.is_empty() && has_file_marker(&row.content)
}

/// Synced documents share a message-local availability reference. Their ids never travel.
pub(super) fn explain_synced_documents(rows: &mut [ChatMessageRow]) {
    for row in rows {
        if has_synced_document(row) {
            row.content.push_str(&format!(
                "\n[Synced documents above. Call read_attachment with id \"{SYNC_PREFIX}{}\" {SYNC_END}",
                row.id
            ));
        }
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
    estimate::tokens(document_block(record).chars().count()) <= REATTACH_MAX_TOKENS
}

/// `(message id, attachment id)` of the documents before `before` that
/// travel whole: the [`REATTACH_MAX`] newest small ones. A large document
/// never counts toward them.
fn reattached(rows: &[ChatMessageRow], before: i64) -> HashSet<(i64, String)> {
    rows.iter()
        .rev()
        .filter(|row| row.role == "user" && row.id < before)
        .flat_map(|row| {
            row.attachments
                .iter()
                .rev()
                .filter(|record| !record.kind.is_image() && small(record))
                .map(move |record| (row.id, record.id.clone()))
        })
        .take(REATTACH_MAX)
        .collect()
}

/// `rows` as the request sees them with the boundary at `before`. In user
/// messages older than `before`, images are flagged so they travel as
/// their stand-in, and every document that is not reattached is removed
/// and named by a reference line appended to the message text. `None`
/// keeps every row as stored.
pub fn project(rows: &[ChatMessageRow], before: Option<i64>) -> Vec<ChatMessageRow> {
    let Some(before) = before else {
        return rows.to_vec();
    };
    let keep = reattached(rows, before);
    rows.iter()
        .map(|row| {
            if row.role != "user" || row.id >= before || row.attachments.is_empty() {
                return row.clone();
            }
            let mut row = row.clone();
            let id = row.id;
            let mut references: Vec<String> = Vec::new();
            row.attachments.retain_mut(|record| {
                if record.kind.is_image() {
                    record.vision_rejected = true;
                    return true;
                }
                if keep.contains(&(id, record.id.clone())) {
                    return true;
                }
                references.push(reference(record));
                false
            });
            if !references.is_empty() {
                if !row.content.trim().is_empty() {
                    row.content.push_str("\n\n");
                }
                row.content.push_str(&references.join("\n"));
            }
            row
        })
        .collect()
}
