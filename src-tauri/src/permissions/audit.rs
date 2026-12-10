//! The audit lines of the permission level and "Allow in this chat".

use crate::tools::audit::{self, AuditEntry};

/// An audit line of this module: `event`/`action` with its outcome and
/// detail.
pub(super) fn audit_entry(event: &str, action: &str, outcome: &str, detail: String) -> AuditEntry {
    AuditEntry {
        ts: audit::timestamp_now_rfc3339(),
        event: event.into(),
        action: action.into(),
        outcome: outcome.into(),
        grant_id: None,
        profile_id: None,
        detail: Some(detail),
    }
}

/// The audit line of a level change.
pub(super) fn level_audit(outcome: &str, detail: String) -> AuditEntry {
    audit_entry("settings", "permission_level", outcome, detail)
}
