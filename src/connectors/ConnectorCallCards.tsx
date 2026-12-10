// The connector cards of one place in the chat: each tool call (connector,
// tool, status, and its arguments and result on demand), the stored calls
// of the reply that follows and the notice that a request went without
// connector tools. A live call waiting for approval shows only its
// approval card.

import { useT } from "../i18n";
import { IconPlug, IconX } from "../icons";
import { cardsAt } from "../browserExtension/extensionMissing";
import { historyAt, type CallEvent, type CallStatus } from "./callCards";
import { ConnectorLetter } from "./ConnectorLetter";
import type { ConnectorCalls } from "./useConnectorCalls";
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
  if (stored.length + cards.length + notices.length === 0) return null;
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
    <div className="connector-notice" role="note" aria-label={t.connectors.title}>
      <p className="connector-notice-text">
        <IconPlug size={14} /> {s.noTools}
      </p>
      <div className="connector-notice-actions">
        <button
          type="button"
          className="icon-btn"
          aria-label={s.dismissNotice}
          title={s.dismissNotice}
          onClick={onDismiss}
        >
          <IconX size={15} />
        </button>
      </div>
    </div>
  );
}
