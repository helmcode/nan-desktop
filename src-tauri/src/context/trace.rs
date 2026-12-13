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

/// A browser result cut in the trace can lose its closing marker. Such a
/// result is wrapped again between fresh markers under the website warning,
/// so replayed history always holds complete pairs. Other messages are
/// returned unchanged.
pub(crate) fn project_round(round: &[Value]) -> Vec<Value> {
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
                .and_then(rewrap);
            if let Some(wrapped) = wrapped {
                message["content"] = wrapped.into();
            }
            message
        })
        .collect()
}

/// Website content in browser results only ever sits between app markers, so
/// unequal counts of opening and closing markers mean the cut lost a closing one.
fn rewrap(text: &str) -> Option<String> {
    let data = text.strip_prefix(TRACE_RESULT_MARKER)?;
    if data.starts_with(WEB_WARNING)
        || data.matches("<<<PAGE ").count() == data.matches("<<<END PAGE ").count()
    {
        return None;
    }
    Some(format!("{TRACE_RESULT_MARKER}{}", wrap_fragment(data)))
}
