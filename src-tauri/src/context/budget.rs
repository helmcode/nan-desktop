use super::{estimate::tokens, fence, read_output, store::OutputStore};
use crate::{chat::ToolCall, turn::TurnTracker};
use serde_json::{Value, json};

pub(super) const LARGE_OUTPUT_CHARS: usize = 16_000;
pub(super) const PREVIEW_CHARS: usize = 8_000;
const LIVE_BUDGET_TOKENS: usize = 50_000;
const MASK_TARGET_TOKENS: usize = 25_000;

#[derive(Default)]
pub(crate) struct TurnBudget {
    pub(crate) store: OutputStore,
    entries: Vec<Entry>,
    latest: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Result,
    Marker,
    Compact,
}

struct Entry {
    // Relative to the live suffix, so rebuilding the history prefix is harmless.
    index: usize,
    label: String,
    chars: usize,
    id: Option<String>,
    previewed: bool,
    web: bool,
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
    match (compact, id) {
        (true, Some(id)) => format!("[Hidden: {id}]"),
        (true, None) => "[Hidden: not kept]".to_owned(),
        (false, Some(id)) => format!(
            "[Earlier result of {} hidden to save context: {} characters, id {id}. Call read_tool_output to read it again.]",
            entry.label,
            count(entry.chars)
        ),
        (false, None) => format!(
            "[Earlier result of {} hidden to save context: {} characters. It was not kept, so it cannot be read again.]",
            entry.label,
            count(entry.chars)
        ),
    }
}

impl TurnBudget {
    #[cfg(test)]
    pub(super) fn with_store(store: OutputStore) -> Self {
        Self {
            store,
            entries: Vec::new(),
            latest: 0,
        }
    }

    pub(crate) fn start_round(&mut self) {
        self.latest = self.entries.len();
    }

    /// Browser output, or a reader page of browser output.
    fn web_source(&self, call: &ToolCall) -> bool {
        crate::browser::tools::is_browser_tool(&call.name)
            || (call.name == read_output::TOOL_NAME
                && read_output::target(&call.arguments).is_some_and(|id| self.store.is_web(&id)))
    }

    pub(crate) fn push(
        &mut self,
        messages: &mut Vec<Value>,
        prefix_len: usize,
        call: &ToolCall,
        content: &str,
        tracker: &mut TurnTracker,
    ) {
        let mut visible = content;
        let preview;
        if covered(&call.name) {
            let chars = content.chars().count();
            let web = self.web_source(call);
            let mut entry = Entry {
                index: messages.len() - prefix_len,
                label: label(call),
                chars,
                id: None,
                previewed: false,
                web,
                shown: Shown::Result,
            };
            // Reader pages are already capped. Their data warning is outside the page.
            if chars > LARGE_OUTPUT_CHARS && call.name != read_output::TOOL_NAME {
                let head: String = content.chars().take(PREVIEW_CHARS).collect();
                let head = if web { fence::wrap(&head) } else { head };
                entry.id = self.store.insert(content, web);
                let rest = match &entry.id {
                    Some(id) => format!(
                        "Full output: {id}. Call read_tool_output to page through it or search it."
                    ),
                    None => "The full output was not kept: this reply already holds as much tool output as it can.".to_owned(),
                };
                preview = format!(
                    "{head}\n[Output truncated: first {} of {} characters shown. {rest}]",
                    count(PREVIEW_CHARS),
                    count(chars)
                );
                visible = &preview;
                entry.previewed = true;
                tracker.truncated_outputs += 1;
            }
            self.entries.push(entry);
        }
        messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": visible}));
    }

    pub(crate) fn before_request(&mut self, live: &mut [Value], tracker: &mut TurnTracker) {
        let older = self.latest;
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
        let sizing = entry.id.clone().unwrap_or_else(OutputStore::new_id);
        let new = tokens(marker(entry, Some(&sizing), compact).chars().count());
        if new >= old {
            return None;
        }
        if entry.id.is_none() && !entry.previewed {
            // A live step reminder can follow the original result.
            let original: String = text.chars().take(entry.chars).collect();
            entry.id = self.store.insert(&original, entry.web);
        }
        let replacement = marker(entry, entry.id.as_deref(), compact);
        let new = tokens(replacement.chars().count());
        message["content"] = replacement.into();
        entry.shown = target;
        Some(old - new)
    }
}
