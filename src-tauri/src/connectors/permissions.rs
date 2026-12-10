//! When a connector tool asks first, the approval card it shows, and its
//! audit entries.
//!
//! A connector in "Always ask" asks for every call; "Allow without asking"
//! (stored, or for this session) runs calls without a card, except tools the
//! server marks as destructive, which ask every time, and calls made after
//! web pages or another connector's results reached the conversation, whose
//! text the user has not seen and may carry instructions (the
//! untrusted-content guard; a connector's own results never guard its next
//! calls). Audit entries name the connector, its host and the tool: never
//! arguments, results or credentials.

use crate::tools::ApprovalRequest;
use crate::tools::audit::{self, AuditEntry};

use super::model::PermissionMode;
use super::tools::Offered;

/// Card action of a call that asks, and audit `action` of every connector
/// call.
const ACTION: &str = "connector_tool";
/// Card action of a destructive tool.
const ACTION_DESTRUCTIVE: &str = "connector_destructive";

/// Whether a call shows an approval card first, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asks {
    /// It runs without a card.
    No,
    /// Its permission asks: "Always ask", or a destructive tool.
    Permission,
    /// Only the untrusted-content guard asks.
    Guard,
}

/// Whether a call shows an approval card first. `guarded` is whether web
/// pages or another connector's results already reached the conversation.
pub fn must_ask(
    mode: PermissionMode,
    session_allowed: bool,
    destructive: bool,
    guarded: bool,
) -> Asks {
    if destructive || (mode == PermissionMode::Ask && !session_allowed) {
        Asks::Permission
    } else if guarded {
        Asks::Guard
    } else {
        Asks::No
    }
}

/// The inline card for a call of `offered` in `conversation_id`, showing
/// the bounded `arguments` preview. `after_untrusted` marks the card as
/// asked only because of the untrusted-content guard.
pub fn approval_request(
    conversation_id: i64,
    offered: &Offered,
    arguments: &str,
    after_untrusted: bool,
) -> ApprovalRequest {
    let action = if offered.destructive {
        ACTION_DESTRUCTIVE
    } else {
        ACTION
    };
    let mut text = format!(
        "El asistente quiere usar la herramienta «{}» del conector {}.",
        offered.tool, offered.connector
    );
    if offered.destructive {
        text.push_str(" El servidor la marca como destructiva: puede borrar o cambiar datos.");
    }
    ApprovalRequest {
        approval_id: String::new(),
        conversation_id: Some(conversation_id),
        action: action.into(),
        title: format!("¿Usar {} de {}?", offered.tool, offered.connector),
        text,
        summary: format!("{} · {}", offered.connector, offered.tool),
        path: None,
        dest_path: None,
        command: None,
        diff_preview: Some(arguments.to_string()),
        permanent: false,
        expires_in_secs: crate::tools::PROPOSAL_TTL.as_secs(),
        after_browsing: after_untrusted,
        share: None,
        action_summary: None,
        in_chrome: false,
        // Connector calls follow their own permission, not "Allow in this
        // chat".
        chat_allow: None,
    }
}

/// One step of a call for the tools audit log. `host` is the connector
/// URL's host only (a path or query could carry a secret).
pub fn audit_entry(
    event: &str,
    outcome: &str,
    offered: &Offered,
    host: &str,
    how: &str,
) -> AuditEntry {
    AuditEntry {
        ts: audit::timestamp_now_rfc3339(),
        event: event.into(),
        action: ACTION.into(),
        outcome: outcome.into(),
        grant_id: None,
        profile_id: None,
        detail: Some(format!(
            "connector \"{}\" ({host}) tool \"{}\"{}: {how}",
            offered.connector,
            offered.tool,
            if offered.destructive {
                " [destructive]"
            } else {
                ""
            }
        )),
    }
}

/// The host of a connector URL, or `"unknown"`.
pub fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(destructive: bool) -> Offered {
        Offered {
            connector_id: "aaaaaaaa11".into(),
            connector: "Tickets".into(),
            tool: "close_issue".into(),
            destructive,
            app: false,
        }
    }

    #[test]
    fn ask_mode_asks_allow_mode_runs_and_destructive_always_asks() {
        assert_eq!(
            must_ask(PermissionMode::Ask, false, false, false),
            Asks::Permission
        );
        assert_eq!(must_ask(PermissionMode::Ask, true, false, false), Asks::No);
        assert_eq!(
            must_ask(PermissionMode::Allow, false, false, false),
            Asks::No
        );
        assert_eq!(
            must_ask(PermissionMode::Allow, false, true, false),
            Asks::Permission
        );
        assert_eq!(
            must_ask(PermissionMode::Allow, true, true, false),
            Asks::Permission
        );
    }

    #[test]
    fn the_guard_asks_only_when_the_permission_would_not() {
        assert_eq!(
            must_ask(PermissionMode::Allow, false, false, true),
            Asks::Guard
        );
        assert_eq!(
            must_ask(PermissionMode::Ask, true, false, true),
            Asks::Guard
        );
        assert_eq!(
            must_ask(PermissionMode::Ask, false, false, true),
            Asks::Permission
        );
        assert_eq!(
            must_ask(PermissionMode::Allow, false, true, true),
            Asks::Permission
        );
        let request = approval_request(7, &offered(false), "{}", true);
        assert!(request.after_browsing);
        assert!(!approval_request(7, &offered(false), "{}", false).after_browsing);
    }

    #[test]
    fn the_card_names_the_connector_and_tool_and_shows_the_arguments() {
        let request = approval_request(7, &offered(false), "{\"id\": 3}", false);
        assert_eq!(request.action, "connector_tool");
        assert_eq!(request.summary, "Tickets · close_issue");
        assert_eq!(request.diff_preview.as_deref(), Some("{\"id\": 3}"));
        assert_eq!(request.conversation_id, Some(7));
        assert!(request.path.is_none() && request.command.is_none());
        let destructive = approval_request(7, &offered(true), "{}", false);
        assert_eq!(destructive.action, "connector_destructive");
        assert!(destructive.text.contains("destructiva"));
    }

    #[test]
    fn audit_entries_carry_the_host_only_and_never_arguments() {
        let host = host_of("https://user:pw@mcp.example.com/path?token=s3cret");
        assert_eq!(host, "mcp.example.com");
        let entry = audit_entry("execute", "ok", &offered(true), &host, "allow mode");
        let detail = entry.detail.unwrap_or_default();
        assert_eq!(entry.action, "connector_tool");
        assert!(detail.contains("Tickets") && detail.contains("close_issue"));
        assert!(detail.contains("[destructive]"));
        assert!(!detail.contains("s3cret") && !detail.contains("pw"));
        assert_eq!(host_of("not a url"), "unknown");
    }
}
