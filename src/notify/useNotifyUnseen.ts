// The unseen state behind the notify bell: whether the bell may show
// (the module answered, or failed for a reason other than being off) and
// whether anything is unseen (its dot). One `unseen` read on mount, again
// whenever a notification is marked seen. With no notify profile it calls
// nothing and reports the bell unavailable.

import { useCallback, useEffect, useState } from "react";
import { getUnseen, isNotifyUnavailable, onNotifySeen, type NotifyProfile } from "./api";

export interface NotifyUnseenState {
  available: boolean;
  unseen: boolean;
  /** The history said the module is off: hide the bell. */
  markUnavailable: () => void;
}

export function useNotifyUnseen(profile: NotifyProfile | null): NotifyUnseenState {
  const [state, setState] = useState<{ available: boolean; unseen: boolean }>({ available: false, unseen: false });

  useEffect(() => {
    if (!profile) {
      setState({ available: false, unseen: false });
      return;
    }
    let alive = true;
    const refresh = (): void => {
      getUnseen(profile).then(
        (reply) => {
          if (!alive) return;
          setState({
            available: true,
            unseen: reply?.notification != null || (reply?.pending ?? 0) > 0,
          });
        },
        (err: unknown) => {
          if (!alive) return;
          // A transient failure keeps the bell (the history may load).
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
  }, [profile]);

  const markUnavailable = useCallback(() => setState({ available: false, unseen: false }), []);
  return { ...state, markUnavailable };
}
