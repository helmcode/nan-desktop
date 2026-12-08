// Wake-up turns: when a child settles and no turn is running, the core
// starts a parent turn by itself (src-tauri/src/subagents/wake.rs). The
// turn has no user message; it streams and ends with the usual chat
// events. `onStart` runs once per started turn with its conversation id.

import { useEffect, useRef } from "react";
import { onTurnStarted } from "./api";
import { parseTurnStarted } from "./types";

export function useWakeTurns(onStart: (conversationId: number) => void): void {
  const handler = useRef(onStart);
  useEffect(() => {
    handler.current = onStart;
  }, [onStart]);

  useEffect(() => {
    let alive = true;
    let off: (() => void) | null = null;
    void onTurnStarted((payload) => {
      const conversationId = parseTurnStarted(payload);
      if (conversationId !== null) handler.current(conversationId);
    }).then(
      (unlisten) => {
        if (alive) off = unlisten;
        else unlisten();
      },
      () => undefined,
    );
    return () => {
      alive = false;
      off?.();
    };
  }, []);
}
