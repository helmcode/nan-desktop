use super::{
    estimate::tokens,
    read_output,
    store::{ID_CHARS, OutputStore},
};
use crate::{chat::ToolCall, turn::TurnTracker};
use serde_json::{Value, json};

pub(super) const LARGE_OUTPUT_CHARS: usize = 16_000;
pub(super) const PREVIEW_CHARS: usize = 8_000;
const LIVE_BUDGET_TOKENS: usize = 50_000;
const MASK_TARGET_TOKENS: usize = 25_000;
pub(crate) const MAX_ROUND_CALLS: usize = 32;

pub(super) fn skipped_calls_note() -> String {
    format!(
        "\n\n[Note from the app: Calls beyond the limit of {MAX_ROUND_CALLS} were not run. Request only the remaining calls in smaller batches.]"
    )
}

/// Keep the recovery instruction outside tool data and the stored trace.
pub(crate) fn note_skipped_calls(messages: &mut [Value]) {
    if let Some(last) = messages.last_mut()
        && last["role"] == "tool"
        && let Value::String(text) = &mut last["content"]
    {
        text.push_str(&skipped_calls_note());
    }
}

#[derive(Default)]
pub(crate) struct TurnBudget {
    pub(super) store: OutputStore,
    entries: Vec<Entry>,
    latest_start: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Result,
    Preview,
    Marker,
    Compact,
}

struct Entry {
    // Relative to the live suffix, so rebuilding the history prefix is harmless.
    index: usize,
    label: String,
    chars: usize,
    id: Option<String>,
    web: bool,
    notice: &'static str,
    shown: Shown,
}

fn count(n: usize) -> String {
    let mut digits = n.to_string();
    let mut i = digits.len();
    while i > 3 {
        i -= 3;
        digits.insert(i, ',');
    }
    digits
}

fn covered(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "list_files"
            | "write_file"
            | "replace_file"
            | "move_path"
            | "delete_path"
            | "run_command"
            | crate::web_search::TOOL_NAME
            | crate::compaction::read_attachment::TOOL_NAME
            | read_output::TOOL_NAME
    ) || crate::browser::tools::is_browser_tool(name)
}

fn label(call: &ToolCall) -> String {
    if call.name == "read_file"
        && let Ok(args) = serde_json::from_str::<Value>(&call.arguments)
        && let Some(path) = args["path"].as_str()
        && let Some(name) = path.rsplit(['/', '\\']).next()
    {
        let short: String = name.chars().take(64).collect();
        return format!("read_file({})", json!(short));
    }
    format!("{}()", call.name)
}

/// The text left in place of a hidden result. The compact form costs at most
/// ten tokens, so every older result fits the budget even at the round cap.
fn marker(entry: &Entry, id: Option<&str>, compact: bool) -> String {
    if compact {
        let label = if entry.notice.is_empty() {
            "Hidden"
        } else {
            "Capped"
        };
        return format!("[{label}: {}]", id.unwrap_or("not kept"));
    }
    match id {
        Some(id) => format!(
            "{}[Earlier result of {} hidden to save context: {} characters, id {id}. Call read_tool_output to read it again.]",
            entry.notice,
            entry.label,
            count(entry.chars)
        ),
        None => format!(
            "{}[Earlier result of {} hidden to save context: {} characters. It was not kept, so it cannot be read again.]",
            entry.notice,
            entry.label,
            count(entry.chars)
        ),
    }
}

impl TurnBudget {
    pub(crate) fn dispatch_reader(&self, call: &ToolCall) -> Option<String> {
        (call.name == read_output::TOOL_NAME)
            .then(|| read_output::run(&self.store, &call.arguments))
    }

    /// Browser output, or a reader page of browser output.
    fn web_source(&self, call: &ToolCall) -> bool {
        crate::browser::tools::is_browser_tool(&call.name)
            || (call.name == read_output::TOOL_NAME
                && read_output::target(&call.arguments).is_some_and(|id| self.store.is_web(&id)))
    }

    /// Append the live tool message and return only the text needed for replay.
    pub(crate) fn push(
        &mut self,
        messages: &mut Vec<Value>,
        prefix_len: usize,
        call: &ToolCall,
        content: String,
        tracker: &mut TurnTracker,
    ) -> String {
        let mut visible = &content;
        let preview;
        if covered(&call.name) {
            let chars = content.chars().count();
            let web = self.web_source(call);
            let outcome = match call.name.as_str() {
                "run_command" | "list_files" => serde_json::from_str::<Value>(&content).ok(),
                _ => None,
            };
            let mut entry = Entry {
                index: messages.len() - prefix_len,
                label: label(call),
                chars,
                id: None,
                web,
                notice: outcome.as_ref().map_or("", read_output::capture_notice),
                shown: Shown::Result,
            };
            // Reader pages are already capped. Their data warning is outside the page.
            if chars > LARGE_OUTPUT_CHARS && call.name != read_output::TOOL_NAME {
                entry.id = self.store.insert_with_notice(&content, web, entry.notice);
                let (shown, rest) = match &entry.id {
                    Some(id) => (PREVIEW_CHARS, format!(
                        "Full output: {id}. Call read_tool_output to page through it or search it."
                    )),
                    None => (LARGE_OUTPUT_CHARS, "The full output was not kept: this reply already holds as much tool output as it can.".to_owned()),
                };
                let head = if web {
                    super::web::preview(&content, shown)
                } else {
                    let mut head = outcome
                        .as_ref()
                        .map(read_output::preview_status)
                        .unwrap_or_default();
                    head.extend(content.chars().take(shown));
                    head
                };
                preview = format!(
                    "{head}\n[Output truncated: first {} of {} characters shown. {rest}]",
                    count(shown),
                    count(chars)
                );
                visible = &preview;
                entry.shown = Shown::Preview;
                tracker.truncated_outputs += 1;
            }
            self.entries.push(entry);
        }
        messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": visible}));
        super::trace::truncate(&content, crate::turn::TRACE_RESULT_CHARS)
    }

    /// Once per model round, outside the retry loop. Protect the last round
    /// while masking older results, then track the next round from this boundary.
    pub(crate) fn begin_round(&mut self, live: &mut [Value], tracker: &mut TurnTracker) {
        let older = std::mem::replace(&mut self.latest_start, self.entries.len());
        let mut total: usize = self.entries[..older]
            .iter()
            .filter_map(|entry| live.get(entry.index)?["content"].as_str())
            .map(|text| tokens(text.chars().count()))
            .sum();
        if total <= LIVE_BUDGET_TOKENS {
            return;
        }

        let mut changed = false;
        // Full markers first. Compact ones only when full markers cannot reach the target.
        for compact in [false, true] {
            for i in 0..older {
                if total <= MASK_TARGET_TOKENS {
                    break;
                }
                if let Some(saved) = self.hide(live, i, compact) {
                    total -= saved;
                    changed = true;
                }
            }
        }
        if changed {
            tracker.masked_batches += 1;
        }
    }

    /// Keep a stored output reachable when an overflow trims the live suffix.
    /// An existing compact marker needs no further change.
    pub(super) fn compact_result(&mut self, live: &mut [Value], index: usize) -> Option<bool> {
        let i = self
            .entries
            .binary_search_by_key(&index, |e| e.index)
            .ok()?;
        if self.entries[i].shown == Shown::Compact {
            return Some(false);
        }
        if self.hide(live, i, true).is_some() {
            return Some(true);
        }
        // The caller supplies a stub for short results. Never store that
        // stub as the original output during a later masking batch.
        self.entries[i].shown = Shown::Compact;
        None
    }

    /// Replace older result `i` by its marker when that saves tokens, and
    /// return the tokens saved.
    fn hide(&mut self, live: &mut [Value], i: usize, compact: bool) -> Option<usize> {
        let entry = self.entries.get_mut(i)?;
        let target = if compact {
            Shown::Compact
        } else {
            Shown::Marker
        };
        if entry.shown == target || entry.shown == Shown::Compact {
            return None;
        }
        let message = live.get_mut(entry.index)?;
        let text = message["content"].as_str()?;
        let old = tokens(text.chars().count());
        if entry.shown == Shown::Result {
            if super::trim::decline_marker(text).is_some() {
                // Preserve the refusal within the compact marker's ten tokens.
                let declined = super::trim::COMPACT_DECLINED;
                let new = tokens(declined.chars().count());
                if new >= old {
                    return None;
                }
                message["content"] = declined.into();
                entry.shown = Shown::Compact;
                return Some(old - new);
            }
            // Only reserve space for a result if its marker would save tokens.
            if tokens(marker(entry, Some(""), compact).chars().count() + ID_CHARS) >= old {
                return None;
            }
            // A live step reminder can follow the original result.
            let end = text
                .char_indices()
                .nth(entry.chars)
                .map_or(text.len(), |(i, _)| i);
            entry.id = self
                .store
                .insert_with_notice(&text[..end], entry.web, entry.notice);
        }
        let replacement = marker(entry, entry.id.as_deref(), compact);
        let new = tokens(replacement.chars().count());
        if new >= old {
            return None;
        }
        message["content"] = replacement.into();
        entry.shown = target;
        Some(old - new)
    }
}
