use super::{TurnBudget, usage};
use crate::{browser, chat, turn};
use serde_json::Value;

const STUB: &str = "[Earlier tool result hidden to save context.]";
pub(super) const COMPACT_DECLINED: &str = "[Declined. Do not retry.]";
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

pub(super) fn is_declined(content: &str) -> bool {
    content == DECLINED || (content.contains("\"declined\"") && result_marker(content) == DECLINED)
}

fn result_marker(content: &str) -> &'static str {
    let content = without_budget_note(content);
    let content = content
        .strip_suffix(&super::budget::skipped_note())
        .unwrap_or(content);
    let Ok(result) = serde_json::from_str::<Value>(content) else {
        return STUB;
    };
    if result["timed_out"] == true {
        return STUB;
    }
    if result["ok"] == false && result["error"] == "declined" {
        return DECLINED;
    }
    let save = &result["save"];
    if result["ok"] == true && save["saved"] == false && save["error"] == "declined" {
        return SAVE_DECLINED;
    }
    STUB
}

#[cfg(test)]
pub fn mask(live: &mut [Value]) -> bool {
    mask_with_budget(live, &mut TurnBudget::default())
}

/// Only the live suffix is passed here. A round can have many results
/// and a trailing user-role browser screenshot. Results and screenshots
/// before the last tool-call block become stubs.
pub(super) fn mask_with_budget(live: &mut [Value], budget: &mut TurnBudget) -> bool {
    let Some(last) = live
        .iter()
        .rposition(|m| m["role"] == "assistant" && m["tool_calls"].is_array())
    else {
        return false;
    };
    let older = &mut live[..last];
    let mut changed = browser::stub_screenshots(older) > 0;
    for (index, result) in older.iter_mut().enumerate() {
        if result["role"] != "tool" {
            continue;
        }
        if let Some(marker) = budget.overflow_marker(index) {
            if result["content"] != marker {
                result["content"] = marker.into();
                changed = true;
            }
            continue;
        }
        result["content"] = match result["content"].as_str() {
            Some(STUB | DECLINED | COMPACT_DECLINED | SAVE_DECLINED) => continue,
            Some(content) => result_marker(content),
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
pub fn history(messages: &mut Vec<Value>, prefix_len: usize, mut to_free: Option<u64>) -> usize {
    let prefix = &messages[..prefix_len];
    // A stored child report travels as a user message within its parent's turn.
    let mut starts = prefix.iter().enumerate().filter_map(|(i, m)| {
        let report = m["content"]
            .as_str()
            .and_then(crate::subagents::child::result_run_id);
        (m["role"] == "user" && report.is_none()).then_some(i)
    });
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
