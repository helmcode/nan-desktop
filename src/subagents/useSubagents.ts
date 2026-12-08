// The live subagent runs of the open conversation: listens to the core's
// card events (through api.ts), merges them by run id, drops malformed
// payloads, and ticks once a second while one of the shown runs is still
// running. The chat shell remounts per realm, so runs never cross accounts.

import { useCallback, useEffect, useMemo, useReducer, useState } from "react";
import { onSubagentDone, onSubagentUpdate, stopSubagent } from "./api";
import { parseDone, parseUpdate, runsReducer, type SubagentRun } from "./types";

export interface SubagentsState {
  /** The open conversation's runs, in start order. */
  runs: SubagentRun[];
  /** The clock the running cards count from. */
  now: number;
  stop: (runId: number) => void;
}

export function useSubagents(conversationId: number | null): SubagentsState {
  const [all, dispatch] = useReducer(runsReducer, [] as SubagentRun[]);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    let alive = true;
    const offs: Array<() => void> = [];
    const keep = (off: () => void): void => {
      if (alive) offs.push(off);
      else off();
    };
    void onSubagentUpdate((payload) => {
      const update = parseUpdate(payload);
      if (update) dispatch({ type: "update", update, at: Date.now() });
    }).then(keep, () => undefined);
    void onSubagentDone((payload) => {
      const done = parseDone(payload);
      if (done) dispatch({ type: "done", done });
    }).then(keep, () => undefined);
    return () => {
      alive = false;
      for (const off of offs) off();
    };
  }, []);

  const runs = useMemo(() => all.filter((run) => run.conversationId === conversationId), [all, conversationId]);
  const ticking = runs.some((run) => run.status === "running");

  useEffect(() => {
    if (!ticking) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [ticking]);

  const stop = useCallback((runId: number) => {
    void stopSubagent(runId).catch(() => undefined);
  }, []);

  return { runs, now, stop };
}
