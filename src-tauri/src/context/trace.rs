use crate::browser::page::{WEB_WARNING, wrap_fragment};
use crate::turn::{TRACE_RESULT_MARKER, truncate_chars};
use serde_json::Value;
use std::collections::HashSet;

/// Reader pages carry a data marker, and stored results carry another.
/// Reserve both ends of a browser fragment before cutting its body.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    let data = text.trim_start_matches(TRACE_RESULT_MARKER);
    if !data.starts_with(WEB_WARNING) || text.chars().nth(max).is_none() {
        return truncate_chars(text, max);
    }

    let Some((head, body)) = text.split_once(">>>\n") else {
        return TRACE_RESULT_MARKER.to_owned();
    };
    let Some((_, nonce)) = head.rsplit_once("<<<PAGE ") else {
        return TRACE_RESULT_MARKER.to_owned();
    };
    let end = format!("\n<<<END PAGE {nonce}>>>");
    let Some(body) = body.strip_suffix(&end) else {
        return TRACE_RESULT_MARKER.to_owned();
    };
    let fixed = head.chars().count() + ">>>\n…".chars().count() + end.chars().count();
    if fixed >= max {
        return TRACE_RESULT_MARKER.to_owned();
    }
    let prefix: String = body.chars().take(max - fixed).collect();
    format!("{head}>>>\n{prefix}…{end}")
}

/// Protect browser results whose stored markers are incomplete or whose
/// JSON needs a further cut to fit the replay budget.
pub(crate) fn project_round(round: &[Value], max: Option<usize>) -> Vec<Value> {
    let browser: HashSet<&str> = round
        .first()
        .and_then(|message| message["tool_calls"].as_array())
        .into_iter()
        .flatten()
        .filter(|call| {
            call["function"]["name"]
                .as_str()
                .is_some_and(crate::browser::tools::is_browser_tool)
        })
        .filter_map(|call| call["id"].as_str())
        .collect();
    round
        .iter()
        .map(|message| {
            let mut message = message.clone();
            let wrapped = message["tool_call_id"]
                .as_str()
                .filter(|id| browser.contains(id))
                .and(message["content"].as_str())
                .and_then(|text| rewrap(text, max));
            if let Some(wrapped) = wrapped {
                message["content"] = wrapped.into();
            }
            message
        })
        .collect()
}

fn rewrap(text: &str, max: Option<usize>) -> Option<String> {
    let data = text.strip_prefix(TRACE_RESULT_MARKER)?;
    if !data.contains("<<<") {
        return None;
    }
    // The truncator reserves both markers for a standalone fragment.
    let cut_json = !data.starts_with(WEB_WARNING)
        && max.is_some_and(|limit| text.chars().nth(limit).is_some());
    if !cut_json && complete_pairs(data) {
        return None;
    }
    Some(format!("{TRACE_RESULT_MARKER}{}", wrap_fragment(data)))
}

fn complete_pairs(data: &str) -> bool {
    let mut markers = data.split("<<<").skip(1);
    while let Some(open) = markers.next() {
        let Some((nonce, _)) = open.strip_prefix("PAGE ").and_then(|s| s.split_once(">>>")) else {
            return false;
        };
        let Some(close) = markers.next() else {
            return false;
        };
        if nonce.is_empty() || !close.starts_with(&format!("END PAGE {nonce}>>>")) {
            return false;
        }
    }
    true
}
