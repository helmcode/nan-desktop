//! The approval card a connector tool call shows when the permission level
//! asks, and the call's audit entries. Audit entries name the connector,
//! its host, the tool and its risk class: never arguments, results or
//! credentials.

use std::time::Duration;

use crate::permissions::{ChatOffer, Risk};
use crate::tools::ApprovalRequest;
use crate::tools::audit::{self, AuditEntry};
use crate::tools::question::Question;

use super::tools::Offered;

/// Card action of a call that asks, and audit `action` of every connector
/// call.
const ACTION: &str = "connector_tool";
/// Card action of a tool the server marks as destructive.
const ACTION_DESTRUCTIVE: &str = "connector_destructive";
/// Card action of a question the server asks.
const ACTION_CONFIRM: &str = "connector_confirm";
/// How long a card waits for the user to finish in the browser.
const OPENED_TTL: Duration = Duration::from_secs(900);

/// The "Allow in this chat" resource of a connector tool: the connector id,
/// the host of its server (`host_of` its URL) and the tool name. Connector
/// ids hold no `@` or `/`, so a connector moved to another server asks
/// again.
pub fn chat_resource(offered: &Offered, host: &str) -> String {
    format!("{}@{host}/{}", offered.connector_id, offered.tool)
}

/// The inline card for a call of `offered` in `conversation_id`, showing
/// the bounded `arguments` preview. `after_browsing` marks the card as
/// asked because of the outside-content guard; `chat_allow` is the "Allow
/// in this chat" offer, when the risk allows one.
pub fn approval_request(
    conversation_id: i64,
    offered: &Offered,
    arguments: &str,
    after_browsing: bool,
    chat_allow: Option<ChatOffer>,
) -> ApprovalRequest {
    let destructive = offered.risk == Risk::ConnectorDestructive;
    let action = if destructive {
        ACTION_DESTRUCTIVE
    } else {
        ACTION
    };
    let mut text = format!(
        "El asistente quiere usar la herramienta «{}» del conector {}.",
        offered.tool, offered.connector
    );
    if destructive {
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
        after_browsing,
        share: None,
        action_summary: None,
        in_chrome: false,
        confirm: None,
        chat_allow,
    }
}

/// The inline card for a `question` the server asks during a call of
/// `offered`. It never offers "Allow in this chat": the server's own
/// options say how long an answer lasts.
pub fn confirm_request(
    conversation_id: i64,
    offered: &Offered,
    arguments: &str,
    question: Question,
) -> ApprovalRequest {
    let wait = match question {
        Question::Opened { .. } => OPENED_TTL,
        Question::Form { .. } | Question::Link { .. } => crate::tools::PROPOSAL_TTL,
    };
    ApprovalRequest {
        expires_in_secs: wait.as_secs(),
        action: ACTION_CONFIRM.into(),
        title: format!("{} pide tu confirmación", offered.connector),
        text: format!(
            "El servidor del conector {} pide confirmación para usar «{}».",
            offered.connector, offered.tool
        ),
        confirm: Some(question),
        ..approval_request(conversation_id, offered, arguments, false, None)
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
            "connector \"{}\" ({host}) tool \"{}\" [{}]: {how}",
            offered.connector,
            offered.tool,
            offered.risk.as_str()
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
    use crate::permissions::{ChatAllowKey, ChatAllows};

    fn offered(risk: Risk) -> Offered {
        Offered {
            connector_id: "aaaaaaaa11".into(),
            connector: "Tickets".into(),
            tool: "close_issue".into(),
            risk,
            app: false,
        }
    }

    #[test]
    fn the_card_names_the_connector_and_tool_and_shows_the_arguments() {
        let request = approval_request(
            7,
            &offered(Risk::ConnectorWrite),
            "{\"id\": 3}",
            false,
            None,
        );
        assert_eq!(request.action, "connector_tool");
        assert_eq!(request.summary, "Tickets · close_issue");
        assert_eq!(request.diff_preview.as_deref(), Some("{\"id\": 3}"));
        assert_eq!(request.conversation_id, Some(7));
        assert!(request.path.is_none() && request.command.is_none());
        assert!(!request.after_browsing && request.chat_allow.is_none());
        let destructive =
            approval_request(7, &offered(Risk::ConnectorDestructive), "{}", true, None);
        assert_eq!(destructive.action, "connector_destructive");
        assert!(destructive.text.contains("destructiva"));
        assert!(destructive.after_browsing);
    }

    #[test]
    fn the_card_carries_the_allow_in_this_chat_offer_it_is_given() {
        let tool = offered(Risk::ConnectorWrite);
        let resource = chat_resource(&tool, "mcp.example.com");
        assert_eq!(resource, "aaaaaaaa11@mcp.example.com/close_issue");
        let key = ChatAllowKey::offered(7, tool.risk, &resource);
        let offer = key.map(|key| ChatAllows::default().offer(key));
        assert!(
            approval_request(7, &tool, "{}", false, offer)
                .chat_allow
                .is_some()
        );
    }

    #[test]
    fn the_chat_allow_resource_changes_with_the_server() {
        let tool = offered(Risk::ConnectorWrite);
        assert_ne!(
            chat_resource(&tool, "mcp.example.com"),
            chat_resource(&tool, "other.example.com")
        );
    }

    #[test]
    fn audit_entries_carry_the_host_and_risk_only_and_never_arguments() {
        let host = host_of("https://user:pw@mcp.example.com/path?token=s3cret");
        assert_eq!(host, "mcp.example.com");
        let entry = audit_entry(
            "decide",
            "ok",
            &offered(Risk::ConnectorDestructive),
            &host,
            "level automatic: asked",
        );
        let detail = entry.detail.unwrap_or_default();
        assert_eq!(entry.action, "connector_tool");
        assert!(detail.contains("Tickets") && detail.contains("close_issue"));
        assert!(detail.contains("[connector_destructive]"));
        assert!(detail.contains("level automatic"));
        assert!(!detail.contains("s3cret") && !detail.contains("pw"));
        assert_eq!(host_of("not a url"), "unknown");
    }
}
