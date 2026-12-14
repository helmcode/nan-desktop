use super::{TurnBudget, budget, usage};
use crate::{browser, chat, turn};
use serde_json::Value;

const STUB: &str = "[Earlier tool result hidden to save context.]";
pub(super) const COMPACT_DECLINED: &str = "[User declined. Do not retry.]";
const DECLINED: &str =
    "[The user declined this action. Do not retry it. Ask the user how to proceed.]";
const SAVE_DECLINED: &str = "[The image was generated. The user declined the proposed copy. \
    The image was not saved to the requested path. Do not retry the save.]";

/// The step reminder follows any skipped-call notice. Strip only exact app notes.
fn without_budget_note(content: &str) -> &str {
    let Some((result, suffix)) = content.rsplit_once("\n\n") else {
        return content;
    };
    let max = chat::MAX_TOOL_ROUNDS;
    if (max - turn::BUDGET_WARNING_ROUNDS..=max)
        .any(|next| turn::budget_note(next, max).as_deref() == Some(suffix))
    {
        result
    } else {
        content
    }
}

pub(super) fn decline_marker(content: &str) -> Option<&'static str> {
    if !content.contains("declined") {
        return None;
    }
    let content = without_budget_note(content);
    let raw = content
        .strip_suffix(&budget::skipped_calls_note())
        .unwrap_or(content);
    let result = serde_json::from_str::<Value>(raw).ok()?;
    if result["timed_out"] == true {
        return None;
    }
    if result["ok"] == false && result["error"] == "declined" {
        return Some(DECLINED);
    }
    let save = &result["save"];
    if result["ok"] == true && save["saved"] == false && save["error"] == "declined" {
        return Some(SAVE_DECLINED);
    }
    None
}

/// Only the live suffix is passed here. A round can have many results
/// and a trailing user-role browser screenshot. Results and screenshots
/// before the last tool-call block become stubs.
pub fn mask(live: &mut [Value], budget: &mut TurnBudget) -> bool {
    let Some(last) = live
        .iter()
        .rposition(|m| m["role"] == "assistant" && m["tool_calls"].is_array())
    else {
        return false;
    };
    let older = &mut live[..last];
    let mut changed = browser::stub_screenshots(older) > 0;
    for index in 0..older.len() {
        if older[index]["role"] != "tool" {
            continue;
        }
        if let Some(compacted) = budget.compact_result(older, index) {
            changed |= compacted;
            continue;
        }
        let result = &mut older[index];
        result["content"] = match result["content"].as_str() {
            Some(STUB | DECLINED | COMPACT_DECLINED | SAVE_DECLINED) => continue,
            Some(content) => decline_marker(content).unwrap_or(STUB),
            None => STUB,
        }
        .into();
        changed = true;
    }
    changed
}

/// Free the requested tokens in whole turns, or all eligible turns when
/// the estimate is unreliable. Keep the two previous turns, current user
/// and live suffix. Each removed non-system message maps to one stored row.
pub fn history(
    messages: &mut Vec<Value>,
    prefix_len: usize,
    mut to_free: Option<u64>,
    rows: &[crate::chat_store::ChatMessageRow],
) -> usize {
    let prefix = &messages[..prefix_len];
    // A child report travels as a user message but belongs to the turn
    // that precedes it. Only a real user prompt can start a retained turn.
    let mut stored = rows.iter();
    let mut starts = Vec::new();
    for (index, message) in prefix.iter().enumerate() {
        if message["role"] == "system" {
            continue;
        }
        let row = stored.next();
        if message["role"] == "user" && row.is_none_or(|row| row.role == "user") {
            starts.push(index);
        }
    }
    let mut starts = starts.into_iter();
    // The last two user starts are never cut points.
    starts.next_back();
    starts.next_back();
    let mut cut = 0;
    for next in starts.skip(1) {
        if to_free == Some(0) {
            break;
        }
        if let Some(needed) = &mut to_free {
            for message in &prefix[cut..next] {
                if message["role"] != "system" {
                    *needed = needed.saturating_sub(usage::message(message));
                }
            }
        }
        cut = next;
    }
    messages
        .extract_if(..cut, |m| m["role"] != "system")
        .count()
}
