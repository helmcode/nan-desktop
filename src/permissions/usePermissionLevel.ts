// The app's permission level: loaded from the core, changed through it. One
// instance lives in App and feeds both Settings and the composer chip.

import { useCallback, useEffect, useRef, useState } from "react";
import { getPermissionLevel, setPermissionLevel, type PermissionLevel } from "./api";

export interface PermissionLevelState {
  /// Null until the core answers, and while it cannot be read.
  level: PermissionLevel | null;
  /// A change is waiting for the core (and for the Full access confirmation).
  busy: boolean;
  /// The last change failed.
  failed: boolean;
  /// Reading the level failed; `reload` reads it again.
  loadFailed: boolean;
  /// Asks the core for a level. False only when the change failed; the level
  /// shown afterwards is the one the core kept.
  choose: (level: PermissionLevel) => Promise<boolean>;
  /// Hides the error of the last failed change.
  clearFailed: () => void;
  reload: () => void;
}

export function usePermissionLevel(): PermissionLevelState {
  const [level, setLevel] = useState<PermissionLevel | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [loadFailed, setLoadFailed] = useState(false);
  const [loadRound, setLoadRound] = useState(0);
  const alive = useRef(true);
  const inFlight = useRef(false);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  useEffect(() => {
    let current = true;
    getPermissionLevel()
      .then((stored) => {
        if (!current) return;
        setLevel(stored);
        setLoadFailed(false);
      })
      .catch(() => {
        if (current) setLoadFailed(true);
      });
    return () => {
      current = false;
    };
  }, [loadRound]);

  const reload = useCallback((): void => {
    setLoadFailed(false);
    setLoadRound((round) => round + 1);
  }, []);

  const clearFailed = useCallback((): void => setFailed(false), []);

  const choose = useCallback(
    async (next: PermissionLevel): Promise<boolean> => {
      if (next === level) return true;
      // One change at a time: a second click while the core (or the Full
      // access confirmation) is still answering is ignored.
      if (inFlight.current) return true;
      inFlight.current = true;
      setBusy(true);
      setFailed(false);
      try {
        const stored = await setPermissionLevel(next);
        if (alive.current) setLevel(stored);
        return true;
      } catch {
        if (alive.current) setFailed(true);
        return false;
      } finally {
        inFlight.current = false;
        if (alive.current) setBusy(false);
      }
    },
    [level],
  );

  return { level, busy, failed, loadFailed, choose, clearFailed, reload };
}
