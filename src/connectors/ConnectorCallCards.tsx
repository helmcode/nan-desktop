// The connector cards of one place in the chat: each tool call (connector,
// tool, status, and its arguments and result on demand), the stored calls
// of the reply that follows, the notice that a request went without
// connector tools, and the suggestion to stop asking for a connector. A
// live call waiting for approval shows only its approval card.

import { useState } from "react";
import { useT } from "../i18n";
import { IconPlug } from "../icons";
import { cardsAt } from "../browserExtension/extensionMissing";
import type { NudgeScope } from "../chat/allowNudge";
import { DismissButton, GrantedLine, ScopeButtons } from "../components/NudgeChoices";
import { historyAt, type CallEvent, type CallStatus, type ConnectorNudge } from "./callCards";
import { ConnectorLetter } from "./ConnectorLetter";
import type { AllowResult, ConnectorCalls } from "./useConnectorCalls";
import "./connectors.css";

export function ConnectorCallCards({
  calls,
  conversationId,
  slot,
  messages,
  onOpenApp,
}: {
  calls: ConnectorCalls;
  conversationId: number | null;
  /** Messages before this place. */
  slot: number;
  /** The conversation's messages; the stored calls of the one right after
   *  this place show here. */
  messages: readonly { id: number }[];
  /** Opens a call's MCP App view in the side panel. */
  onOpenApp?: (card: CallEvent) => void;
}) {
  const { state } = calls;
  const total = messages.length;
  const stored = historyAt(state, conversationId, messages[slot]?.id ?? null).filter(isShown);
  const cards = cardsAt(state.cards, conversationId, slot, total).filter(isShown);
  const notices = cardsAt(state.notices, conversationId, slot, total);
  const nudges = cardsAt(state.nudges, conversationId, slot, total);
  if (stored.length + cards.length + notices.length + nudges.length === 0) return null;
  return (
    <>
      {stored.map((card) => (
        <CallCardView key={`stored-${card.callId}`} card={card} onOpenApp={onOpenApp} />
      ))}
      {cards.map((card) => (
        <CallCardView key={card.callId} card={card} onOpenApp={onOpenApp} />
      ))}
      {notices.map((notice) => (
        <NoToolsCard
          key={`notice-${notice.conversationId}`}
          onDismiss={() => calls.dismissNotice(notice.conversationId)}
        />
      ))}
      {nudges.map((nudge) => (
        <NudgeCard
          key={`nudge-${nudge.connectorId}`}
          nudge={nudge}
          onAllow={(scope) => calls.allow(nudge, scope)}
          onDismiss={() => calls.dismissNudge(nudge)}
        />
      ))}
    </>
  );
}

/** A card's status once it shows: a call waiting for approval shows its
 *  approval card instead. */
type ShownStatus = Exclude<CallStatus, "approval">;
type ShownCall = CallEvent & { status: ShownStatus };

/** Whether a card shows: not while it waits for approval. */
function isShown<T extends CallEvent>(card: T): card is T & { status: ShownStatus } {
  return card.status !== "approval";
}

function CallCardView({ card, onOpenApp }: { card: ShownCall; onOpenApp?: (card: CallEvent) => void }) {
  const t = useT();
  const s = t.connectors.calls;
  const failed = card.status === "error";
  return (
    <>
      <details className={`connector-call connector-call-${card.status}`}>
        <summary className="connector-call-head">
          <ConnectorLetter name={card.connector} />
          <span className="connector-call-title">{s.title(card.tool, card.connector)}</span>
          <span className="connector-call-status">{s.status[card.status]}</span>
        </summary>
        <div className="connector-call-body">
          <span className="connector-call-label">{s.arguments}</span>
          <pre>{card.arguments}</pre>
          {card.result !== null && (
            <>
              <span className="connector-call-label">{failed ? s.error : s.result}</span>
              <pre>{card.result}</pre>
            </>
          )}
          {card.truncated && <p className="connector-call-note">{s.truncated}</p>}
        </div>
      </details>
      {onOpenApp && card.app && card.status === "done" && (
        <button
          type="button"
          className="btn btn-secondary btn-sm connector-call-open"
          aria-label={t.connectors.apps.openLabel(card.tool)}
          onClick={() => onOpenApp(card)}
        >
          {t.connectors.apps.open}
        </button>
      )}
    </>
  );
}

function NoToolsCard({ onDismiss }: { onDismiss: () => void }) {
  const t = useT();
  const s = t.connectors.calls;
  return (
    <div className="nudge-card" role="note" aria-label={t.connectors.title}>
      <p className="nudge-text">
        <IconPlug size={14} /> {s.noTools}
      </p>
      <div className="nudge-actions">
        <DismissButton onDismiss={onDismiss} />
      </div>
    </div>
  );
}

function NudgeCard({
  nudge,
  onAllow,
  onDismiss,
}: {
  nudge: ConnectorNudge;
  onAllow: (scope: NudgeScope) => Promise<AllowResult>;
  onDismiss: () => void;
}) {
  const t = useT();
  const s = t.connectors.calls;
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  if (nudge.allowed) {
    return (
      <GrantedLine
        text={nudge.allowed === "always" ? s.allowedAlways(nudge.connector) : s.allowedSession(nudge.connector)}
      />
    );
  }

  const choose = async (scope: NudgeScope): Promise<void> => {
    setBusy(true);
    const result = await onAllow(scope);
    setBusy(false);
    setFailed(result === "failed");
  };
  return (
    <div className="nudge-card" role="group" aria-label={t.nudge.region}>
      <p className="nudge-text">{s.nudge(nudge.connector)}</p>
      {failed && (
        <p className="inline-error" role="alert">
          {t.connectors.actionFailed}
        </p>
      )}
      <div className="nudge-actions">
        <ScopeButtons disabled={busy} onChoose={(scope) => void choose(scope)} />
        <DismissButton onDismiss={onDismiss} />
      </div>
    </div>
  );
}
