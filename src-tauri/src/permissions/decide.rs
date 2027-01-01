//! [`decide`]: the decision table from risk class and level to run or ask.

use super::{ChatAllowKey, PermissionLevel, Risk};

/// What the caller knows about the moment of the action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Context {
    /// The assistant read outside content (web pages or connector results)
    /// in the current task of this conversation.
    pub guard: bool,
    /// The user chose "Allow in this chat" for this action class on this
    /// resource in this conversation.
    pub allowed_in_chat: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunReason {
    /// The level lets it run.
    Level,
    /// "Allow in this chat".
    AllowedInChat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskReason {
    /// The level asks for this risk.
    Level,
    /// The outside-content guard (Automatic only).
    Guard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Run(RunReason),
    Ask(AskReason),
}

impl Decision {
    pub const fn runs(self) -> bool {
        matches!(self, Self::Run(_))
    }

    /// The audit detail: the level and why it ran or asked.
    pub fn audit_detail(self, level: PermissionLevel) -> String {
        let reason = match self {
            Self::Run(RunReason::Level) => "ran without asking",
            Self::Run(RunReason::AllowedInChat) => "allowed in this chat",
            Self::Ask(AskReason::Level) => "asked",
            Self::Ask(AskReason::Guard) => {
                "asked: the assistant read web pages or connector results in this task"
            }
        };
        format!("level {}: {reason}", level.as_str())
    }
}

/// Whether `risk` runs without asking at `level`, before the guard and
/// "Allow in this chat". Pure.
const fn level_runs(level: PermissionLevel, risk: Risk) -> bool {
    match risk {
        Risk::Read | Risk::BrowserSite | Risk::ConnectorRead => true,
        Risk::FileChange | Risk::RunCommand | Risk::BrowserDevtools | Risk::ConnectorWrite => {
            !matches!(level, PermissionLevel::Ask)
        }
        Risk::MoveOrDelete
        | Risk::Share
        | Risk::BrowserSendOrPublish
        | Risk::BrowserDelete
        | Risk::ConnectorDestructive => matches!(level, PermissionLevel::Full),
        Risk::AlwaysAsk => false,
    }
}

/// The decision table (SPEC "Decision table"). Pure.
pub fn decide(level: PermissionLevel, risk: Risk, context: Context) -> Decision {
    if risk == Risk::AlwaysAsk {
        return Decision::Ask(AskReason::Level);
    }
    if context.allowed_in_chat && risk.chat_allowable() {
        return Decision::Run(RunReason::AllowedInChat);
    }
    if !level_runs(level, risk) {
        return Decision::Ask(AskReason::Level);
    }
    if level == PermissionLevel::Automatic && context.guard && risk.guarded() {
        return Decision::Ask(AskReason::Guard);
    }
    Decision::Run(RunReason::Level)
}

/// [`decide`] for an action whose "Allow in this chat" key is `key` (`None`
/// when its risk cannot be allowed in a chat): `allows` answers whether the
/// user chose "Allow in this chat" for the key, and `guard` is the
/// outside-content guard. Pure apart from `allows`.
pub fn decide_keyed(
    level: PermissionLevel,
    risk: Risk,
    key: Option<&ChatAllowKey>,
    guard: bool,
    allows: impl FnOnce(&ChatAllowKey) -> bool,
) -> Decision {
    let allowed_in_chat = key.is_some_and(allows);
    decide(
        level,
        risk,
        Context {
            guard,
            allowed_in_chat,
        },
    )
}

/// Whether the level allows, once, the call a connector's server asks
/// permission for while it runs, so the user is not asked. Pure.
pub fn answers_server(level: PermissionLevel, risk: Risk) -> bool {
    match level {
        PermissionLevel::Ask => false,
        PermissionLevel::Automatic => risk == Risk::ConnectorRead,
        PermissionLevel::Full => risk != Risk::AlwaysAsk,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::BrowserStep;
    use PermissionLevel::{Ask, Automatic, Full};

    const R: bool = true;
    const A: bool = false;

    /// The SPEC table, row by row: (kinds, runs in Ask, Automatic, Full).
    const TABLE: &[(&[&str], [bool; 3])] = &[
        (&["read_file", "list_files"], [R, R, R]),
        (
            &["write_file", "replace_file", "save_image", "write_website"],
            [A, R, R],
        ),
        (&["move_path", "delete_path"], [A, A, R]),
        (&["run_command"], [A, R, R]),
        (&["share_artifact"], [A, A, R]),
        (&["browser_site"], [R, R, R]),
        (&["browser_devtools"], [A, R, R]),
        (&["browser_send_or_publish", "browser_delete"], [A, A, R]),
        (
            &["browser_login", "browser_payment", "browser_local_site"],
            [A, A, A],
        ),
        (&["connector_read"], [R, R, R]),
        (&["connector_write"], [A, R, R]),
        (&["connector_destructive"], [A, A, R]),
    ];

    /// The risk production code gives each row's action: tool kinds go
    /// through [`Risk::from_kind`], browser steps through
    /// [`Risk::for_browser`], connector tools through
    /// [`Risk::for_connector`], and `share_artifact` is always
    /// [`Risk::Share`].
    fn risk_of(kind: &str) -> Risk {
        match kind {
            "share_artifact" => Risk::Share,
            "connector_read" => Risk::for_connector(true, false),
            "connector_write" => Risk::for_connector(false, false),
            "connector_destructive" => Risk::for_connector(false, true),
            "browser_site" => Risk::for_browser(BrowserStep::Site, false),
            "browser_devtools" => Risk::for_browser(BrowserStep::Devtools, false),
            "browser_send_or_publish" => Risk::for_browser(BrowserStep::SendOrPublish, false),
            "browser_delete" => Risk::for_browser(BrowserStep::Delete, false),
            "browser_login" => Risk::for_browser(BrowserStep::Login, false),
            "browser_payment" => Risk::for_browser(BrowserStep::Payment, false),
            "browser_local_site" => Risk::for_browser(BrowserStep::Site, true),
            _ => Risk::from_kind(kind),
        }
    }

    #[test]
    fn a_server_is_answered_for_reads_in_automatic_and_for_every_tool_in_full() {
        let risks = [
            Risk::ConnectorRead,
            Risk::ConnectorWrite,
            Risk::ConnectorDestructive,
        ];
        for (level, expected) in [
            (Ask, [false, false, false]),
            (Automatic, [true, false, false]),
            (Full, [true, true, true]),
        ] {
            assert_eq!(risks.map(|risk| answers_server(level, risk)), expected);
        }
    }

    #[test]
    fn every_cell_of_the_decision_table_holds() {
        for (kinds, expected) in TABLE {
            for kind in *kinds {
                for (level, runs) in [Ask, Automatic, Full].into_iter().zip(expected) {
                    let decision = decide(level, risk_of(kind), Context::default());
                    assert_eq!(decision.runs(), *runs, "{kind} at {level:?}");
                }
            }
        }
    }

    #[test]
    fn the_guard_asks_only_in_automatic_and_only_for_changes_commands_and_connector_writes() {
        let guard = Context {
            guard: true,
            allowed_in_chat: false,
        };
        for kind in [
            "write_file",
            "replace_file",
            "save_image",
            "write_website",
            "run_command",
            "connector_write",
        ] {
            let risk = risk_of(kind);
            assert_eq!(
                decide(Automatic, risk, guard),
                Decision::Ask(AskReason::Guard),
                "{kind}"
            );
            assert_eq!(
                decide(Full, risk, guard),
                Decision::Run(RunReason::Level),
                "{kind}"
            );
            assert_eq!(
                decide(Ask, risk, guard),
                Decision::Ask(AskReason::Level),
                "{kind}"
            );
        }
        for kind in [
            "read_file",
            "browser_site",
            "browser_devtools",
            "connector_read",
        ] {
            assert!(decide(Automatic, risk_of(kind), guard).runs(), "{kind}");
        }
    }

    #[test]
    fn allow_in_this_chat_beats_the_level_and_the_guard_but_never_deletes_or_what_always_asks() {
        let allowed = Context {
            guard: true,
            allowed_in_chat: true,
        };
        for level in [Ask, Automatic, Full] {
            for risk in [
                Risk::FileChange,
                Risk::RunCommand,
                Risk::BrowserSendOrPublish,
                Risk::ConnectorWrite,
            ] {
                assert_eq!(
                    decide(level, risk, allowed),
                    Decision::Run(RunReason::AllowedInChat),
                    "{risk:?} at {level:?}"
                );
            }
            assert_eq!(
                decide(level, Risk::AlwaysAsk, allowed),
                Decision::Ask(AskReason::Level)
            );
        }
        for risk in [
            Risk::MoveOrDelete,
            Risk::BrowserDelete,
            Risk::Share,
            Risk::ConnectorDestructive,
        ] {
            assert_eq!(
                decide(Ask, risk, allowed),
                Decision::Ask(AskReason::Level),
                "{risk:?}"
            );
            assert_eq!(
                decide(Automatic, risk, allowed),
                Decision::Ask(AskReason::Level),
                "{risk:?}"
            );
        }
    }

    #[test]
    fn a_keyed_decision_asks_allows_only_for_its_key_and_passes_the_guard() {
        let key = ChatAllowKey::new(4, Risk::FileChange, "g1");
        let allowed = |asked: &ChatAllowKey| *asked == key;
        let write = Risk::FileChange;
        assert_eq!(
            decide_keyed(Ask, write, Some(&key), false, allowed),
            Decision::Run(RunReason::AllowedInChat)
        );
        let other = ChatAllowKey::new(4, Risk::FileChange, "g2");
        assert_eq!(
            decide_keyed(Ask, write, Some(&other), false, allowed),
            Decision::Ask(AskReason::Level)
        );
        assert_eq!(
            decide_keyed(Ask, write, None, false, |_| true),
            Decision::Ask(AskReason::Level)
        );
        assert_eq!(
            decide_keyed(Automatic, write, None, true, |_| false),
            Decision::Ask(AskReason::Guard)
        );
    }

    #[test]
    fn the_audit_detail_names_the_level_and_the_reason() {
        assert_eq!(
            Decision::Run(RunReason::Level).audit_detail(Automatic),
            "level automatic: ran without asking"
        );
        assert_eq!(
            Decision::Run(RunReason::AllowedInChat).audit_detail(Ask),
            "level ask: allowed in this chat"
        );
        assert_eq!(
            Decision::Ask(AskReason::Level).audit_detail(Full),
            "level full: asked"
        );
        assert!(
            Decision::Ask(AskReason::Guard)
                .audit_detail(Automatic)
                .contains("web pages")
        );
    }
}
