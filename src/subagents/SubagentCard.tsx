// One card per subagent run, in the chat. Running, it shows the agent, the
// task, the model, the elapsed time, the current step, the counters and a
// Stop button. Settled, it shows how the run ended and its report (folded)
// or its error. Stored result rows render with the same card.

import type { ReactNode } from "react";
import { useT } from "../i18n";
import { IconBook, IconCheck, IconStop, IconTerminal } from "../icons";
import { Markdown } from "../Markdown";
import { elapsedSeconds } from "../chat/TurnIndicator";
import type { ChatMessageRow } from "../types";
import { elapsedAt, lastTextOf, runFromResultRow, storedRunIds, type AgentName, type SubagentRun } from "./types";
import "./subagents.css";

function AgentIcon({ agent }: { agent: AgentName }): ReactNode {
  if (agent === "general") return <IconTerminal size={15} />;
  if (agent === "verifier") return <IconCheck size={15} />;
  return <IconBook size={15} />;
}

export function SubagentCard({
  run,
  now,
  onStop,
  onOpenLink,
}: {
  run: SubagentRun;
  now: number;
  onStop?: (runId: number) => void;
  /** Opens a link of the report (the chat's link handler). */
  onOpenLink?: (url: string) => void;
}) {
  const t = useT();
  const s = t.subagents;
  const running = run.status === "running";
  const seconds = elapsedSeconds(0, elapsedAt(run, now));
  const lastText = run.status === "error" ? lastTextOf(run.summary) : null;
  return (
    <article
      className={`subagent-card subagent-${run.status}`}
      data-testid="subagent-card"
      data-run-id={run.runId}
      aria-label={s.cardLabel(s.agents[run.agent], run.description)}
    >
      <header className="subagent-head">
        <span className="subagent-icon" aria-hidden="true">
          <AgentIcon agent={run.agent} />
        </span>
        <span className="subagent-title" title={run.description}>
          <span className="subagent-agent">{s.agents[run.agent]}</span>
          {" · "}
          <span className="subagent-description">{run.description}</span>
        </span>
        {run.model && (
          <span className="subagent-model" title={run.model}>
            {run.model}
          </span>
        )}
        {running ? (
          <span className="subagent-elapsed" aria-hidden="true">
            {t.chat.turnElapsed(seconds)}
          </span>
        ) : (
          <span className="subagent-status">{s.status[run.status]}</span>
        )}
        {running && onStop && (
          <button
            type="button"
            className="icon-btn subagent-stop"
            aria-label={s.stopLabel(run.description)}
            title={s.stop}
            onClick={() => onStop(run.runId)}
          >
            <IconStop size={13} />
          </button>
        )}
      </header>
      {running && (
        <p className="subagent-step" role="status">
          {run.phase === "tool" && run.toolName ? (
            <>
              {s.runningTool} <code className="subagent-tool">{run.toolName}</code>
            </>
          ) : run.phase === "thinking" ? (
            s.thinking
          ) : (
            s.starting
          )}
          <span className="subagent-counters">{s.counters(run.rounds, run.toolCalls)}</span>
        </p>
      )}
      {run.status === "completed" && run.summary.length > 0 && (
        <details className="subagent-summary">
          <summary>{s.showResult}</summary>
          <Markdown text={run.summary} onOpenLink={onOpenLink} />
        </details>
      )}
      {run.status === "error" && <p className="subagent-error">{s.errors[run.errorKind ?? "other"]}</p>}
      {lastText && (
        <details className="subagent-summary">
          <summary>{s.showLastText}</summary>
          <p className="subagent-last-text">{lastText}</p>
        </details>
      )}
      {run.status === "cancelled" && <p className="subagent-note">{s.stoppedNote}</p>}
      {run.status === "interrupted" && <p className="subagent-note">{s.interruptedNote}</p>}
    </article>
  );
}

/** A stored `subagent_result` row as its settled card. */
export function SubagentResult({
  message,
  onOpenLink,
}: {
  message: ChatMessageRow;
  onOpenLink?: (url: string) => void;
}) {
  const run = runFromResultRow(message);
  if (!run) return null;
  return (
    <div className="subagent-row" id={`msg-${message.id}`}>
      <SubagentCard run={run} now={0} onOpenLink={onOpenLink} />
    </div>
  );
}

/** The open conversation's live cards, minus runs its stored rows show. */
export function SubagentCards({
  runs,
  now,
  messages,
  onStop,
  onOpenLink,
}: {
  runs: SubagentRun[];
  now: number;
  messages: ChatMessageRow[];
  onStop: (runId: number) => void;
  onOpenLink?: (url: string) => void;
}) {
  const stored = storedRunIds(messages);
  const live = runs.filter((run) => !stored.has(run.runId));
  if (live.length === 0) return null;
  return (
    <div className="subagent-cards">
      {live.map((run) => (
        <SubagentCard key={run.runId} run={run} now={now} onStop={onStop} onOpenLink={onOpenLink} />
      ))}
    </div>
  );
}
