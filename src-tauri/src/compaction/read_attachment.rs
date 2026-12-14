//! `read_attachment`: the model reads back a document of the current
//! conversation that the request carries only as a reference line.

use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

use super::attachments::SYNC_PREFIX;
use crate::attachments::{AttachmentRecord, PdfPages, UNTRUSTED_NOTE, neutralize_delimiters};
use crate::chat_store::ChatMessageRow;
use crate::context::estimate;

pub const TOOL_NAME: &str = "read_attachment";
/// Most characters one call returns, and the default.
pub const MAX_LIMIT: usize = 8_000;
const DELEGATION_TOKENS: usize = 15_000;
const DELEGATION_PAGES: usize = 10;

pub(super) fn is_large(record: &AttachmentRecord, chars: usize) -> bool {
    estimate::tokens(chars) > DELEGATION_TOKENS
        || record
            .pdf_pages
            .as_ref()
            .is_some_and(|pages| pages.count > DELEGATION_PAGES)
}

fn delegation(id: &str) -> Value {
    json!({
        "message": "For a focused answer, delegate to a subagent. Replace <question> with the user's question. For full text, follow next_offset.",
        "tool": crate::subagents::TOOL_NAME,
        "arguments": {
            "agent": crate::subagents::agents::Agent::Explore.name(),
            "description": "Answer attachment question",
            "prompt": format!(
                "Use read_attachment with id {}. Answer only this question: <question>. \
                 Cite the page, sheet or section and character offset for every fact. \
                 Use the offset alone if no label exists.", json!(id)
            )
        }
    })
}

const NOT_ON_DEVICE: &str = "The text of this document is only stored on the device where the \
     user attached it, so it cannot be read here. Tell the user, and ask them to attach it again \
     if it is needed.";
const NOT_FOUND: &str = "No document with this id in this conversation. Copy the id exactly \
     from the document's reference line.";

pub fn tool_definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": TOOL_NAME,
            "description": "Read a document the user attached earlier in this conversation, \
                named in the history by a line like [Document \"name\" (N characters), id ...]. \
                For synced documents, use the id by the file markers to check availability. \
                Returns up to `limit` characters from `offset`. With `match`, returns only the \
                lines that contain that text (case-insensitive), each with its character offset; \
                a matching line longer than `limit` is cut.",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "The document id from the reference line."
                    },
                    "offset": {
                        "type": "integer",
                        "description": "First character to read (default 0)."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Characters to return (default and maximum 8000)."
                    },
                    "match": {
                        "type": "string",
                        "description": "Return only the lines that contain this text."
                    }
                },
                "required": ["id"]
            }
        }
    })
}

/// Offered once a user message of the conversation has a document, so the
/// tool list stays the same from then on.
pub(super) fn offered(rows: &[ChatMessageRow]) -> bool {
    rows.iter().any(|row| {
        row.synced_document
            || (row.role == "user" && row.attachments.iter().any(|record| !record.kind.is_image()))
    })
}

pub fn offer(rows: &[ChatMessageRow], tools: &mut Vec<Value>) -> bool {
    let available = offered(rows);
    if available {
        tools.push(tool_definition());
    }
    available
}

#[derive(Debug, Deserialize)]
struct Arguments {
    id: String,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default, rename = "match")]
    pattern: Option<String>,
}

/// The tool result for the model's raw `arguments`.
pub fn run(conn: &Connection, conversation_id: i64, arguments: &str) -> String {
    run_with_delegation(conn, conversation_id, arguments, true)
}

pub(crate) fn run_with_delegation(
    conn: &Connection,
    conversation_id: i64,
    arguments: &str,
    can_delegate: bool,
) -> String {
    let Ok(arguments) = serde_json::from_str::<Arguments>(arguments) else {
        return failure(
            "invalid_call",
            "Pass the document id from its reference line, for example {\"id\": \"...\"}. \
             offset and limit, when given, must be non-negative integers.",
        );
    };
    match read(conn, conversation_id, &arguments, can_delegate) {
        Ok(result) => result,
        Err(_) => failure(
            "unavailable",
            "The conversation could not be read. Try again.",
        ),
    }
}

fn read(
    conn: &Connection,
    conversation_id: i64,
    arguments: &Arguments,
    can_delegate: bool,
) -> rusqlite::Result<String> {
    if let Some(message_id) = arguments
        .id
        .strip_prefix(SYNC_PREFIX)
        .and_then(|id| id.parse::<i64>().ok())
    {
        let synced: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE conversation_id = ?1 AND id = ?2
             AND role = 'user' AND synced_document = 1)",
            (conversation_id, message_id),
            |row| row.get(0),
        )?;
        return Ok(if synced {
            failure("not_on_device", NOT_ON_DEVICE)
        } else {
            failure("not_found", NOT_FOUND)
        });
    }

    let mut stmt = conn.prepare_cached(
        "SELECT attachments FROM messages
         WHERE conversation_id = ?1 AND role = 'user' AND attachments IS NOT NULL
         ORDER BY id",
    )?;
    let mut rows = stmt.query([conversation_id])?;
    let mut has_local_text = false;
    while let Some(row) = rows.next()? {
        let raw = row.get_ref(0)?.as_str()?;
        let records: Vec<AttachmentRecord> = serde_json::from_str(raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
        for record in &records {
            if record.id == arguments.id {
                return Ok(page(record, arguments, can_delegate));
            }
            has_local_text |= !record.kind.is_image() && record.text.is_some();
        }
    }
    Ok(if has_local_text {
        failure("not_found", NOT_FOUND)
    } else {
        failure("not_on_device", NOT_ON_DEVICE)
    })
}

fn page(record: &AttachmentRecord, arguments: &Arguments, can_delegate: bool) -> String {
    if record.kind.is_image() {
        return failure(
            "not_a_document",
            "This id is an image, not a document; its description is in the history.",
        );
    }
    let Some(text) = record.text.as_deref() else {
        return failure("not_on_device", NOT_ON_DEVICE);
    };
    if text.trim().is_empty() {
        return failure("no_text", "No readable text was found in this file.");
    }
    let offset = arguments.offset.unwrap_or(0);
    let limit = arguments.limit.unwrap_or(MAX_LIMIT).clamp(1, MAX_LIMIT);
    let total = text.chars().count();
    let large = is_large(record, total);
    let pages = record.pdf_pages.as_ref().filter(|_| large);
    let pattern = arguments
        .pattern
        .as_deref()
        .filter(|p| !p.trim().is_empty());
    let (body, next, matches) = match (pattern, pages) {
        (Some(pattern), pages) => matching_lines(text, offset, limit, pattern, pages),
        (None, Some(pages)) => {
            let (body, end) = pdf_chunk(text, offset, limit, pages);
            (body, (end < total).then_some(end), None)
        }
        (None, None) => {
            let body = chars(text, offset, limit);
            let end = offset.saturating_add(body.chars().count());
            (body.to_string(), (end < total).then_some(end), None)
        }
    };
    let body = if matches.is_some() {
        body.trim_end()
    } else {
        &body
    };
    let mut result = json!({
        "ok": true,
        "name": record.name,
        "total_chars": total,
        "offset": offset,
        "next_offset": next,
        "content": block(record, body),
        "note": UNTRUSTED_NOTE,
    });
    if let Some(matches) = matches {
        result["matches"] = json!(matches);
    } else if can_delegate && offset == 0 && limit == MAX_LIMIT && large {
        // Sort ahead of content so a budget preview includes the task.
        result["attachment_delegation"] = delegation(&record.id);
    }
    if record.truncated {
        result["cut_when_attached"] = json!(true);
    }
    result.to_string()
}

/// Label the first fragment and each page boundary. Only source characters
/// advance the cursor, even when a read starts halfway through a page.
fn pdf_chunk(text: &str, offset: usize, limit: usize, pages: &PdfPages) -> (String, usize) {
    let mut page = pages.starts.partition_point(|&start| start <= offset);
    let mut body = String::new();
    let mut end = offset;
    let mut labels = 0;
    for ch in text.chars().skip(offset).take(limit) {
        if end == offset || pages.starts.get(page) == Some(&end) {
            // Bound label overhead for documents with many nearly empty pages.
            if end - offset + labels >= MAX_LIMIT {
                break;
            }
            if end != offset {
                page += 1;
            }
            let label = format!("## Page {page} of {} [{end}]\n", pages.count);
            labels += label.len();
            body.push_str(&label);
        }
        body.push(ch);
        end += 1;
    }
    (body, end)
}

/// Up to `limit` characters of `text` from character `offset`.
fn chars(text: &str, offset: usize, limit: usize) -> &str {
    let start = byte_index(text, offset);
    let rest = &text[start..];
    &rest[..byte_index(rest, limit)]
}

fn byte_index(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(index, _)| index)
}

/// The lines from character `offset` on that contain `pattern` (any case),
/// each as `[offset] line`, within `limit` characters. Also the offset of
/// the first matching line left out, and how many lines were returned.
fn matching_lines(
    text: &str,
    offset: usize,
    limit: usize,
    pattern: &str,
    pages: Option<&PdfPages>,
) -> (String, Option<usize>, Option<usize>) {
    let needle = unicase::UniCase::new(pattern).to_folded_case();
    let mut body = String::new();
    let mut used = 0;
    let mut count = 0;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let line_start = start;
        start += line.chars().count();
        let line = line.trim_end_matches(['\n', '\r']);
        if line_start < offset
            || !unicase::UniCase::new(line)
                .to_folded_case()
                .contains(&needle)
        {
            continue;
        }
        let entry = if let Some(pages) = pages {
            let page = pages.starts.partition_point(|&start| start <= line_start);
            format!("[{line_start}] Page {page} of {}: {line}\n", pages.count)
        } else {
            format!("[{line_start}] {line}\n")
        };
        let size = entry.chars().count();
        if count > 0 && used + size > limit {
            return (body, Some(line_start), Some(count));
        }
        body.push_str(chars(&entry, 0, limit));
        used += size;
        count += 1;
    }
    (body, None, Some(count))
}

fn block(record: &AttachmentRecord, body: &str) -> String {
    format!(
        "<attached_file name=\"{}\">\n{}\n</attached_file>",
        record.name,
        neutralize_delimiters(body)
    )
}

fn failure(error: &str, message: &str) -> String {
    json!({ "ok": false, "error": error, "message": message }).to_string()
}
