// The live subagent runs of the open conversation: listens to the core's
// card events (through api.ts), merges them by run id, drops malformed
// payloads, and ticks once a second while one of the shown runs is still
// running. The chat shell remounts per realm, so runs never cross accounts.
//
// It also reports wake-up turns: when a child settles and no turn is
// running, the core starts a parent turn by itself
// (src-tauri/src/subagents/wake.rs), with no user message, that streams
// and ends with the usual chat events. `onWakeTurn` runs once per started
// turn with its conversation id.
//
// A settled run whose stored result row the open chat has loaded is
// absorbed: the row is its card from then on, so an edit that deletes the
// row does not bring the live card back.

import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { DONE_EVENT, listenPayload, stopSubagent, TURN_STARTED_EVENT, UPDATE_EVENT } from "./api";
import type { ChatMessageRow } from "../types";
import { parseDone, parseTurnStarted, parseUpdate, runsReducer, storedRunIds, type SubagentRun } from "./types";

export interface SubagentsState {
  /** The open conversation's runs, in start order. */
  runs: SubagentRun[];
  /** The clock the running cards count from. */
  now: number;
  stop: (runId: number) => void;
}

export function useSubagents(
  conversationId: number | null,
  onWakeTurn: (conversationId: number) => void,
  messages: ReadonlyArray<ChatMessageRow> = [],
): SubagentsState {
  const [all, dispatch] = useReducer(runsReducer, [] as SubagentRun[]);
  const [now, setNow] = useState(() => Date.now());
  const wakeTurn = useRef(onWakeTurn);
  useEffect(() => {
    wakeTurn.current = onWakeTurn;
  }, [onWakeTurn]);

  useEffect(() => {
    let alive = true;
    const offs: Array<() => void> = [];
    const keep = (off: () => void): void => {
      if (alive) offs.push(off);
      else off();
    };
    void listenPayload(UPDATE_EVENT, (payload) => {
      const update = parseUpdate(payload);
      if (update) dispatch({ type: "update", update, at: Date.now() });
    }).then(keep, () => undefined);
    void listenPayload(DONE_EVENT, (payload) => {
      const done = parseDone(payload);
      if (done) dispatch({ type: "done", done });
    }).then(keep, () => undefined);
    void listenPayload(TURN_STARTED_EVENT, (payload) => {
      const started = parseTurnStarted(payload);
      if (started !== null) wakeTurn.current(started);
    }).then(keep, () => undefined);
    return () => {
      alive = false;
      for (const off of offs) off();
    };
  }, []);

  const stored = useMemo(() => storedRunIds(messages), [messages]);
  useEffect(() => {
    if (conversationId !== null && stored.size > 0) dispatch({ type: "absorb", conversationId, runIds: stored });
  }, [conversationId, stored, all]);

  const runs = useMemo(
    () => all.filter((run) => run.conversationId === conversationId && !run.absorbed),
    [all, conversationId],
  );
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
