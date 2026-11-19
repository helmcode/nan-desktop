// The unseen state behind the user menu entry: whether the entry may show
// (the module answered, or failed for a reason other than being off) and
// whether anything is unseen (its dot). One `unseen` read on mount, again
// whenever a notification is marked seen. Disabled (Helmcode) it calls
// nothing and reports the entry unavailable.

import { useCallback, useEffect, useState } from "react";
import { getUnseen, isNotifyUnavailable, onNotifySeen } from "./api";

export interface NotifyUnseenState {
  available: boolean;
  unseen: boolean;
  /** The history said the module is off: hide the entry. */
  markUnavailable: () => void;
}

export function useNotifyUnseen(enabled: boolean): NotifyUnseenState {
  const [state, setState] = useState<{ available: boolean; unseen: boolean }>({ available: false, unseen: false });

  useEffect(() => {
    if (!enabled) {
      setState({ available: false, unseen: false });
      return;
    }
    let alive = true;
    const refresh = (): void => {
      getUnseen().then(
        (reply) => {
          if (!alive) return;
          setState({
            available: true,
            unseen: reply?.notification != null || (reply?.pending ?? 0) > 0,
          });
        },
        (err: unknown) => {
          if (!alive) return;
          // A transient failure keeps the entry (the history may load).
          setState({ available: !isNotifyUnavailable(err), unseen: false });
        },
      );
    };
    refresh();
    const off = onNotifySeen(refresh);
    return () => {
      alive = false;
      off();
    };
  }, [enabled]);

  const markUnavailable = useCallback(() => setState({ available: false, unseen: false }), []);
  return { ...state, markUnavailable };
}
