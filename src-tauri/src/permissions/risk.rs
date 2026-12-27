//! [`Risk`]: how risky an action is, which is what the level looks at.

/// The risk class of one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Risk {
    /// `read_file`, `list_files`.
    Read,
    /// `write_file`, `replace_file`, `save_image`, `write_website`.
    FileChange,
    /// `move_path`, `delete_path`.
    MoveOrDelete,
    /// `run_command`.
    RunCommand,
    /// `share_artifact`.
    Share,
    /// Using a public website (`browser_site`).
    BrowserSite,
    /// Reading a site's console and network activity (`browser_devtools`).
    BrowserDevtools,
    /// Sending or publishing on a website (card kind `browser_irreversible`).
    BrowserSendOrPublish,
    /// Deleting on a website (card kind `browser_irreversible` too; same
    /// table cells, but never allowed in a chat).
    BrowserDelete,
    /// Signing in, paying, a local-network address, the always-ask site
    /// list, and any kind this version does not know: asked at every level.
    AlwaysAsk,
    /// A connector tool the server marks `readOnlyHint: true`.
    ConnectorRead,
    /// A connector tool that writes, or has no annotations.
    ConnectorWrite,
    /// A connector tool the server marks `destructiveHint: true`.
    ConnectorDestructive,
}

/// What a browser step does, as far as its risk goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserStep {
    /// Using a site (navigating, reading, clicking, typing).
    Site,
    /// Reading the site's console and network activity.
    Devtools,
    Login,
    Payment,
    SendOrPublish,
    Delete,
}

impl Risk {
    /// The risk of a file or command action (`ToolAction::kind`). Unknown
    /// kinds are [`Risk::AlwaysAsk`] (fail closed). Pure.
    pub fn from_kind(kind: &str) -> Self {
        match kind {
            "read_file" | "list_files" => Self::Read,
            "write_file" | "replace_file" | "save_image" | "write_website" => Self::FileChange,
            "move_path" | "delete_path" => Self::MoveOrDelete,
            "run_command" => Self::RunCommand,
            _ => Self::AlwaysAsk,
        }
    }

    /// The risk of a browser step on a page. `always_ask_page`: the page is
    /// on the local network or on the always-ask site list, where using
    /// the site or reading its devtools always asks. Signing in and paying
    /// always ask. Pure.
    pub const fn for_browser(step: BrowserStep, always_ask_page: bool) -> Self {
        match step {
            BrowserStep::Site | BrowserStep::Devtools if always_ask_page => Self::AlwaysAsk,
            BrowserStep::Site => Self::BrowserSite,
            BrowserStep::Devtools => Self::BrowserDevtools,
            BrowserStep::Login | BrowserStep::Payment => Self::AlwaysAsk,
            BrowserStep::SendOrPublish => Self::BrowserSendOrPublish,
            BrowserStep::Delete => Self::BrowserDelete,
        }
    }

    /// The risk of a connector tool from its annotations. Only explicit
    /// hints count; a tool marked both read-only and destructive is
    /// destructive (fail closed). Pure.
    pub const fn for_connector(read_only: bool, destructive: bool) -> Self {
        if destructive {
            Self::ConnectorDestructive
        } else if read_only {
            Self::ConnectorRead
        } else {
            Self::ConnectorWrite
        }
    }

    /// A stable name for audit lines.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::FileChange => "file_change",
            Self::MoveOrDelete => "move_or_delete",
            Self::RunCommand => "run_command",
            Self::Share => "share",
            Self::BrowserSite => "browser_site",
            Self::BrowserDevtools => "browser_devtools",
            Self::BrowserSendOrPublish => "browser_send_or_publish",
            Self::BrowserDelete => "browser_delete",
            Self::AlwaysAsk => "always_ask",
            Self::ConnectorRead => "connector_read",
            Self::ConnectorWrite => "connector_write",
            Self::ConnectorDestructive => "connector_destructive",
        }
    }

    /// Covered by the outside-content guard in Automatic: after the
    /// assistant read web pages or connector results in the current task,
    /// these ask until the user's next message.
    pub const fn guarded(self) -> bool {
        matches!(
            self,
            Self::FileChange | Self::RunCommand | Self::ConnectorWrite
        )
    }

    /// "Allow in this chat" may be offered for it. Never for deletes and
    /// moves (files, web or destructive connector tools), shares, or what
    /// always asks.
    pub const fn chat_allowable(self) -> bool {
        matches!(
            self,
            Self::FileChange | Self::RunCommand | Self::BrowserSendOrPublish | Self::ConnectorWrite
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_maps_to_its_risk_and_unknown_kinds_always_ask() {
        let cases = [
            ("read_file", Risk::Read),
            ("list_files", Risk::Read),
            ("write_file", Risk::FileChange),
            ("replace_file", Risk::FileChange),
            ("save_image", Risk::FileChange),
            ("write_website", Risk::FileChange),
            ("move_path", Risk::MoveOrDelete),
            ("delete_path", Risk::MoveOrDelete),
            ("run_command", Risk::RunCommand),
            ("browser_login", Risk::AlwaysAsk),
            ("browser_payment", Risk::AlwaysAsk),
            ("browser_local_site", Risk::AlwaysAsk),
            ("something_new", Risk::AlwaysAsk),
        ];
        for (kind, risk) in cases {
            assert_eq!(Risk::from_kind(kind), risk, "{kind}");
        }
    }

    #[test]
    fn every_browser_step_maps_to_its_risk_and_always_ask_pages_always_ask() {
        let cases = [
            (BrowserStep::Site, Risk::BrowserSite),
            (BrowserStep::Devtools, Risk::BrowserDevtools),
            (BrowserStep::Login, Risk::AlwaysAsk),
            (BrowserStep::Payment, Risk::AlwaysAsk),
            (BrowserStep::SendOrPublish, Risk::BrowserSendOrPublish),
            (BrowserStep::Delete, Risk::BrowserDelete),
        ];
        for (step, risk) in cases {
            assert_eq!(Risk::for_browser(step, false), risk, "{step:?}");
        }
        for step in [
            BrowserStep::Site,
            BrowserStep::Devtools,
            BrowserStep::Login,
            BrowserStep::Payment,
        ] {
            assert_eq!(Risk::for_browser(step, true), Risk::AlwaysAsk, "{step:?}");
        }
    }

    #[test]
    fn connector_annotations_map_to_their_risk_and_destructive_wins() {
        assert_eq!(Risk::for_connector(true, false), Risk::ConnectorRead);
        assert_eq!(Risk::for_connector(false, false), Risk::ConnectorWrite);
        assert_eq!(Risk::for_connector(false, true), Risk::ConnectorDestructive);
        assert_eq!(Risk::for_connector(true, true), Risk::ConnectorDestructive);
        assert_eq!(Risk::ConnectorRead.as_str(), "connector_read");
        assert_eq!(Risk::ConnectorWrite.as_str(), "connector_write");
        assert_eq!(Risk::ConnectorDestructive.as_str(), "connector_destructive");
    }

    #[test]
    fn changes_commands_and_connector_writes_are_guarded_and_deletes_are_never_allowed_in_a_chat() {
        assert!(Risk::FileChange.guarded() && Risk::RunCommand.guarded());
        assert!(Risk::ConnectorWrite.guarded());
        for risk in [
            Risk::MoveOrDelete,
            Risk::Share,
            Risk::BrowserSendOrPublish,
            Risk::Read,
            Risk::ConnectorRead,
            Risk::ConnectorDestructive,
        ] {
            assert!(!risk.guarded(), "{risk:?}");
        }
        for risk in [
            Risk::FileChange,
            Risk::RunCommand,
            Risk::BrowserSendOrPublish,
            Risk::ConnectorWrite,
        ] {
            assert!(risk.chat_allowable(), "{risk:?}");
        }
        for risk in [
            Risk::MoveOrDelete,
            Risk::BrowserDelete,
            Risk::Share,
            Risk::AlwaysAsk,
            Risk::Read,
            Risk::ConnectorRead,
            Risk::ConnectorDestructive,
        ] {
            assert!(!risk.chat_allowable(), "{risk:?}");
        }
    }
}
