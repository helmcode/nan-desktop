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
  // `profile` travels with the state: the reset below compares it during
  // render, so a profile change never renders the previous profile's dot
  // (waiting for the new `unseen` to resolve would).
  const [state, setState] = useState<{ profile: NotifyProfile | null; available: boolean; unseen: boolean }>(
    { profile, available: false, unseen: false },
  );
  if (state.profile !== profile) setState({ profile, available: false, unseen: false });

  useEffect(() => {
    if (!profile) return;
    let alive = true;
    const refresh = (): void => {
      getUnseen(profile).then(
        (reply) => {
          if (!alive) return;
          setState({
            profile,
            available: true,
            unseen: reply?.notification != null || (reply?.pending ?? 0) > 0,
          });
        },
        (err: unknown) => {
          if (!alive) return;
          // A transient failure keeps the bell (the history may load).
          setState({ profile, available: !isNotifyUnavailable(err), unseen: false });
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

  const markUnavailable = useCallback(
    () => setState((prev) => ({ ...prev, available: false, unseen: false })),
    [],
  );
  return { available: state.available, unseen: state.unseen, markUnavailable };
}
