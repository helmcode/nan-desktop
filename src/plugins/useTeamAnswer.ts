// Putting an answer of the core into the library of the team.

import { useCallback, useLayoutEffect, useRef } from "react";
import type { TeamProps } from "../skills/SkillsView";
import type { CacheView } from "../skills/team";
import { isReread } from "./teamState";

/** Changes the library with an answer asked for when it was `before`. If it
 *  was read again since, nobody knows which one is newer: the answer is left
 *  out and the library is read once more, as the core has both. */
export function useTeamAnswer({ state, onState, onRetry }: TeamProps): (
  before: CacheView,
  change: (view: CacheView) => CacheView,
) => void {
  /** Null once the screen is closed, which no longer sees the library. */
  const latest = useRef<CacheView | null>(null);
  useLayoutEffect(() => {
    latest.current = state.view;
    return () => {
      latest.current = null;
    };
  }, [state.view]);
  return useCallback(
    (before, change) => {
      onState((prev) => (isReread(prev.view, before) ? prev : { ...prev, view: change(prev.view) }));
      if (!latest.current || isReread(latest.current, before)) onRetry();
    },
    [onState, onRetry],
  );
}
