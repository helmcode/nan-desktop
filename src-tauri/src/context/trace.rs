use crate::browser::page::WEB_WARNING;
use crate::turn::{TRACE_RESULT_MARKER, truncate_chars};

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
