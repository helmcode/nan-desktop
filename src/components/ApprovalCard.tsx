// S14: inline approval card in the chat stream. Pending: icon + action
// summary + Deny, Allow in this chat (when the core offers it) and Allow
// in place. Resolved: a single line with the outcome.
// The card is an affordance only; the core mediates every decision.

import { useId, type ReactNode } from "react";
import type { ApprovalCardState } from "../chat/approvals";
import type { ConfirmAsk, ShareAsk } from "../core";
import { isOpen } from "../chat/approvals";
import { useT } from "../i18n";
import { isConnectorAction } from "../connectors/types";
import { Markdown } from "../Markdown";
import "./ApprovalShare.css";
import {
  IconCheck,
  IconFile,
  IconFolder,
  IconGlobe,
  IconImage,
  IconMove,
  IconPlug,
  IconShare,
  IconTerminal,
  IconTrash,
  IconX,
} from "../icons";

// Action kinds are the core's ToolAction::kind() values.
function actionIcon(action: string): ReactNode {
  switch (action) {
    case "delete_path":
      return <IconTrash size={16} />;
    case "run_command":
      return <IconTerminal size={16} />;
    case "move_path":
      return <IconMove size={16} />;
    case "save_image":
      return <IconImage size={16} />;
    case "share_artifact":
      return <IconShare size={16} />;
    case "connector_tool":
    case "connector_destructive":
    case "connector_confirm":
      return <IconPlug size={16} />;
    case "write_website":
    case "browser_site":
    case "browser_site_used":
    case "browser_local_site":
    case "browser_login":
    case "browser_payment":
    case "browser_irreversible":
    case "browser_devtools":
      return <IconGlobe size={16} />;
    case "read_file":
    case "list_files":
      return <IconFolder size={16} />;
    default:
      return <IconFile size={16} />;
  }
}

/// What a share_artifact card asks: who gets the file, the expiry and, for
/// a public link or community recipients, the risk the "Allow" accepts.
function ShareDetails({ share }: { share: ShareAsk }) {
  const t = useT();
  const who =
    share.audience === "public"
      ? t.shareTool.who.public
      : share.audience === "org"
        ? t.shareTool.who.org
        : t.shareTool.who.emails(share.recipients.join(", "));
  const risk =
    share.risk === "public"
      ? t.artifacts.riskV1.public
      : share.risk === "external"
        ? t.artifacts.riskV1.community
        : null;
  return (
    <>
      {share.source !== "folder" && (
        <span className="approval-detail">
          {share.source === "website"
            ? t.shareTool.fromWebsite
            : share.source === "generated"
              ? t.shareTool.fromGenerated
              : t.shareTool.fromConversation}
        </span>
      )}
      {share.title && <span className="approval-detail">{t.shareTool.titleLabel(share.title)}</span>}
      <span className="approval-detail approval-share-who">{who}</span>
      {share.notify && <span className="approval-detail">{t.shareTool.notify}</span>}
      <span className="approval-detail">{t.shareTool.expires(share.expires_days)}</span>
      <span className="approval-detail">{t.artifacts.snapshotBefore}</span>
      {risk && (
        <span className="approval-detail approval-share-risk" role="note">
          {risk} {t.shareTool.allowIsAck}
        </span>
      )}
    </>
  );
}

/// The server's question, as it wrote it: the app names who asks above it.
function ConfirmQuestion({ confirm }: { confirm: ConfirmAsk }) {
  const t = useT();
  return (
    <div className="approval-confirm-message" role="region" aria-label={t.approval.serverMessage} tabIndex={0}>
      <Markdown text={confirm.message} />
    </div>
  );
}

export function ApprovalCard({
  card,
  onRespond,
  onAllowInChat,
  onChoose,
}: {
  card: ApprovalCardState;
  onRespond: (id: string, granted: boolean) => void;
  /// "Allow in this chat"; the button shows only when the card offers it.
  onAllowInChat: (id: string) => void;
  /// One of the options of a server's question (`card.confirm`).
  onChoose: (id: string, choice: ConfirmAsk["choices"][number]) => void;
}) {
  const t = useT();
  const durationId = useId();
  const chatScopeId = useId();
  const summary = card.share
    ? t.shareTool.ask
    : (t.approval.actions[card.action] ?? t.approval.actions.unknown);
  const danger =
    card.action === "delete_path" ||
    card.action === "run_command" ||
    card.action === "browser_payment" ||
    card.action === "browser_irreversible" ||
    card.action === "connector_destructive";
  const detail = (card.inChrome ? t.approval.chromeDetails[card.action] : undefined) ?? t.approval.details[card.action];

  if (card.notice) {
    return (
      <div className="approval-line granted" role="status">
        {actionIcon(card.action)}
        <span className="approval-line-text">{summary}</span>
        <code className="approval-line-target" title={card.target}>
          {card.target}
        </code>
      </div>
    );
  }

  if (!isOpen(card)) {
    const granted = card.status === "granted";
    const outcome = !granted
      ? card.confirm ? t.approval.notAnswered : t.approval.denied
      : card.confirm ? (card.chosen ? t.approval.answered(card.chosen) : t.approval.answeredPlain)
      : card.allowedInChat ? t.approval.allowedInChat : t.approval.allowed;
    return (
      <div className={`approval-line${granted ? " granted" : " denied"}`} role="status">
        {granted ? <IconCheck size={14} /> : <IconX size={14} />}
        <span className="approval-line-text">
          {outcome}: {summary}
        </span>
        <code className="approval-line-target" title={card.target}>
          {card.target}
        </code>
        {!granted && card.expired && <span className="approval-line-reason">{t.approval.expired}</span>}
      </div>
    );
  }

  const sending = card.status === "sending";
  // A site grant is remembered for the chat. Other approvals are one-off
  // unless the core explicitly offers a scoped "Allow in this chat".
  const site = card.action === "browser_site" || card.action === "browser_local_site";
  const scope = card.action === "run_command" ? t.approval.chatCommands
    : card.action === "browser_irreversible" ? t.approval.chatPosts
    : card.action === "connector_tool" || card.action === "connector_destructive" ? t.approval.chatConnector
    : t.approval.chatFiles;
  return (
    <div
      className={`approval-card${danger ? " danger" : ""}${card.share ? " approval-card-share" : ""}`}
      role="group"
      aria-label={t.approval.region}
    >
      <span className="approval-icon" aria-hidden="true">
        {actionIcon(card.action)}
      </span>
      <div className="approval-text">
        <strong>{summary}</strong>
        {card.share && <strong className="approval-share-file">{card.share.file_name}</strong>}
        <code className="approval-target" title={card.target}>
          {card.target}
        </code>
        {card.destination && (
          <span className="approval-destination">
            {t.approval.to} <code title={card.destination}>{card.destination}</code>
          </span>
        )}
        {card.cwd && (
          <span className="approval-destination">
            {t.approval.inFolder} <code title={card.cwd}>{card.cwd}</code>
          </span>
        )}
        {card.actionSummary && (
          <span className="approval-detail approval-action-summary">{t.approval.actionSummary(card.actionSummary)}</span>
        )}
        {detail && <span className="approval-detail">{detail}</span>}
        {card.confirm && <ConfirmQuestion confirm={card.confirm} />}
        {card.share && <ShareDetails share={card.share} />}
        {card.afterBrowsing && <span className="approval-detail">{t.approval.afterBrowsing}</span>}
        {card.permanent && <span className="approval-permanent">{t.approval.permanent}</span>}
        {card.diffPreview && (
          <details className="approval-diff">
            <summary>{isConnectorAction(card.action) ? t.approval.arguments : t.approval.changes}</summary>
            <pre>{card.diffPreview}</pre>
          </details>
        )}
        {!card.confirm && (
          <span className="approval-duration" id={durationId}>
            {site ? t.approval.siteDuration : t.approval.once}
          </span>
        )}
        {card.allowInChat && <span className="approval-duration" id={chatScopeId}>{scope}</span>}
        {card.failed && (
          <span className="approval-error" role="alert">
            {card.chatNotOffered ? t.approval.chatNotOffered : t.approval.failed}
          </span>
        )}
      </div>
      <div className="approval-actions">
        {sending ? (
          <span className="approval-sending" role="status">
            {t.approval.sending}
          </span>
        ) : card.confirm ? (
          <>
            <button type="button" className="btn btn-ghost btn-sm" onClick={() => onRespond(card.id, false)}>
              {t.approval.cancelCall}
            </button>
            {card.confirm.choices.map((choice) => (
              <button
                key={choice.value}
                type="button"
                className="btn btn-secondary btn-sm approval-choice"
                onClick={() => onChoose(card.id, choice)}
              >
                {choice.label}
              </button>
            ))}
          </>
        ) : (
          <>
            <button type="button" className="btn btn-ghost btn-sm" onClick={() => onRespond(card.id, false)}>
              {t.approval.deny}
            </button>
            {card.allowInChat && (
              <button type="button" className="btn btn-secondary btn-sm" aria-describedby={chatScopeId} onClick={() => onAllowInChat(card.id)}>
                {t.approval.allowInChat}
              </button>
            )}
            <button
              type="button"
              className={`btn btn-sm ${danger ? "btn-warn-solid" : "btn-primary"}`}
              aria-describedby={durationId}
              onClick={() => onRespond(card.id, true)}
            >
              {t.approval.allow}
            </button>
          </>
        )}
      </div>
    </div>
  );
}
