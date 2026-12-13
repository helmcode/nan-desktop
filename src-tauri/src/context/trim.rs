use super::usage;
use crate::{browser, chat, turn};
use serde_json::Value;

const STUB: &str = "[Earlier tool result hidden to save context.]";
const DECLINED: &str =
    "[The user declined this action. Do not retry it. Ask the user how to proceed.]";
const SAVE_DECLINED: &str = "[The image was generated. The user declined the proposed copy. \
    The image was not saved to the requested path. Do not retry the save.]";

/// Only an exact suffix from `turn::apply_budget_note` belongs outside the JSON.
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

fn result_marker(content: &str) -> &'static str {
    let Ok(result) = serde_json::from_str::<Value>(without_budget_note(content)) else {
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

/// Only the live suffix is passed here. A round can have many results
/// and a trailing user-role browser screenshot. Results and screenshots
/// before the last tool-call block become stubs.
pub fn mask(live: &mut [Value]) -> bool {
    let Some(last) = live
        .iter()
        .rposition(|m| m["role"] == "assistant" && m["tool_calls"].is_array())
    else {
        return false;
    };
    let older = &mut live[..last];
    let mut changed = browser::stub_screenshots(older) > 0;
    for result in older {
        if result["role"] != "tool" {
            continue;
        }
        result["content"] = match result["content"].as_str() {
            Some(STUB | DECLINED | SAVE_DECLINED) => continue,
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
    let mut starts = prefix
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m["role"] == "user").then_some(i));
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
