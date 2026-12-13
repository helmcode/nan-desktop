use super::usage;
use crate::{browser, telemetry};
use serde_json::Value;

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
    const STUB: &str = "[Earlier tool result hidden to save context.]";
    const DECLINED: &str =
        "[The user declined this action. Do not retry it. Ask the user how to proceed.]";
    for result in older {
        if result["role"] != "tool" || result["content"] == STUB || result["content"] == DECLINED {
            continue;
        }
        let outcome = result["content"]
            .as_str()
            .map(telemetry::tool_outcome_from_result);
        result["content"] = match outcome {
            Some(telemetry::ToolOutcome::Denied) => DECLINED,
            _ => STUB,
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
