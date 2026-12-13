use super::usage;
use crate::browser;
use serde_json::Value;

/// Only the live suffix is passed here. A round can have many results
/// and a trailing user-role browser screenshot. Results and screenshots
/// before the last tool-call block become stubs.
pub fn mask(live: &mut [Value]) {
    let Some(last) = live
        .iter()
        .rposition(|m| m["role"] == "assistant" && m["tool_calls"].is_array())
    else {
        return;
    };
    let older = &mut live[..last];
    browser::stub_screenshots(older);
    for result in older {
        if result["role"] == "tool" {
            result["content"] = "[Earlier tool result hidden to save context.]".into();
        }
    }
}

/// A composed plain prefix has one non-system message per stored row.
/// Keep the current user message and the preceding two user-led turns.
/// With `force`, at least one eligible turn goes even when the estimate
/// already fits. Return the number of skipped rows for any later image
/// fallback.
pub fn history(
    prefix: &mut Vec<Value>,
    live: &[Value],
    tools: &[Value],
    window: Option<u64>,
    mut calibrated: Option<u64>,
    force: bool,
) -> usize {
    let target = window.map_or(0, |w| (u128::from(w) * 4 / 5) as u64);
    let mut remaining = usage::request(prefix, tools) + usage::request(live, &[]);
    let starts: Vec<usize> = prefix
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m["role"] == "user").then_some(i))
        .collect();
    let mut cut = 0;
    for &next in starts.iter().take(starts.len().saturating_sub(2)).skip(1) {
        // Removing the first user turn invalidates a measured prefix.
        if calibrated.take().unwrap_or(remaining) <= target && !(force && cut == 0) {
            break;
        }
        for message in &prefix[cut..next] {
            if message["role"] != "system" {
                remaining -= usage::message(message);
            }
        }
        cut = next;
    }
    let mut index = 0;
    let before = prefix.len();
    prefix.retain(|m| {
        let keep = index >= cut || m["role"] == "system";
        index += 1;
        keep
    });
    before - prefix.len()
}
