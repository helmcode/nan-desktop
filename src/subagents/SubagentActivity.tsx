// While subagents work, one quiet line each under the conversation: that a
// subagent is working and its current step, with a "Stop" link. Settled runs
// and stored result rows show nothing: subagents are the assistant's tool,
// so their outcome (a failure included) reaches the user only through the
// assistant's own reply.

import { useT } from "../i18n";
import type { ChatMessageRow } from "../types";
import { storedRunIds, type SubagentRun } from "./types";
import "./subagents.css";

function Step({ run }: { run: SubagentRun }) {
  const s = useT().subagents;
  if (run.phase === "tool" && run.toolName) return <>{`${s.runningTool} ${run.toolName}`}</>;
  return <>{run.phase === "thinking" ? s.thinking : s.starting}</>;
}

/** The open conversation's running subagents, one line each. */
export function SubagentActivity({
  runs,
  messages,
  onStop,
}: {
  runs: SubagentRun[];
  messages: ChatMessageRow[];
  onStop: (runId: number) => void;
}) {
  const s = useT().subagents;
  const stored = storedRunIds(messages);
  const working = runs.filter((run) => run.status === "running" && !stored.has(run.runId));
  if (working.length === 0) return null;
  return (
    <div className="subagent-activity">
      {working.map((run) => (
        <p key={run.runId} className="subagent-line" data-testid="subagent-line" role="status" title={run.description}>
          <span className="subagent-pulse" aria-hidden="true" />
          {s.working}
          {" · "}
          <span className="subagent-step">
            <Step run={run} />
          </span>
          <button
            type="button"
            className="subagent-stop"
            aria-label={s.stopLabel(run.description)}
            onClick={() => onStop(run.runId)}
          >
            {s.stop}
          </button>
        </p>
      ))}
    </div>
  );
}
