// Runs the notify client cycle once per session for the signed-in user
// (spec REQ-9): the critical ones one by one (asking `unseen` again after
// each `seen`), then at most one normal, then stop. The server already orders
// `unseen` (criticals oldest first, then the most recent normal), so the
// client only stops after the first normal one. Criticals are capped per
// session ([`MAX_CRITICALS`]) and a repeated id ends the cycle: a platform
// that keeps answering would otherwise trap the user in an alertdialog it
// cannot dismiss, one image download per turn. Mounted only for a profile
// with notifications.

import { useCallback, useEffect, useRef, useState } from "react";
import { announceNotifySeen, getUnseen, isNotifyUnavailable, markSeen, type Notification, type NotifyProfile } from "./api";
import { claimNotifyCycle, finishNotifyCycle, releaseNotifyCycle } from "./cycle";
import { NotifyModal } from "./NotifyModal";
import type { NotifyView } from "./safety";

/** Criticals shown in one cycle: enough for a real incident, bounded for a
 *  server that keeps returning new ones. */
export const MAX_CRITICALS = 3;

export function NotifyHost({
  profile,
  userKey,
  onOpenView,
  onShowAll,
}: {
  profile: NotifyProfile;
  /** The signed-in account (realm): one cycle per account per session. */
  userKey: string;
  onOpenView: (view: NotifyView) => void;
  /** "See all (n)": acknowledges the shown one, then opens the history. */
  onShowAll?: () => void;
}) {
  const [current, setCurrent] = useState<{ notification: Notification; pending: number } | null>(null);
  // What to do once the current notification is acknowledged.
  const afterClose = useRef<(() => void) | null>(null);
  // Ids already acknowledged, so markSeen runs once per notification.
  const acknowledged = useRef(new Set<string>());

  useEffect(() => {
    if (!claimNotifyCycle(userKey)) return;
    let alive = true;
    let finished = false;
    // Ids shown in this cycle: a critical whose `seen` failed comes back
    // from `unseen`; stop instead of showing it in a loop.
    const shown = new Set<string>();
    let criticals = 0;

    const finish = (persist: boolean): void => {
      finished = true;
      afterClose.current = null;
      finishNotifyCycle(userKey, persist);
    };

    const step = async (): Promise<void> => {
      let next: Notification | null | undefined;
      let pending = 0;
      try {
        const reply = await getUnseen(profile);
        next = reply?.notification;
        pending = reply?.pending ?? 0;
      } catch (err) {
        if (alive) finish(isNotifyUnavailable(err));
        return;
      }
      if (!alive) return;
      if (!next || shown.has(next.id)) {
        finish(true);
        return;
      }
      shown.add(next.id);
      if (next.priority === "critical") {
        if (criticals >= MAX_CRITICALS) {
          finish(true);
          return;
        }
        criticals += 1;
        afterClose.current = () => void step();
      } else {
        afterClose.current = () => finish(true);
      }
      setCurrent({ notification: next, pending });
    };

    void step();
    return () => {
      alive = false;
      if (!finished) releaseNotifyCycle(userKey);
    };
  }, [profile, userKey]);

  const handleClose = useCallback(() => {
    const id = current?.notification.id;
    if (!id || acknowledged.current.has(id)) return;
    acknowledged.current.add(id);
    const next = afterClose.current;
    setCurrent(null);
    // Seen first, then the next `unseen` (it must not return this one).
    markSeen(profile, id)
      .then(announceNotifySeen, () => {})
      .finally(() => next?.());
  }, [profile, current]);

  const handleShowAll = useCallback(() => {
    handleClose();
    onShowAll?.();
  }, [handleClose, onShowAll]);

  if (!current) return null;
  return (
    <NotifyModal
      profile={profile}
      key={current.notification.id}
      notification={current.notification}
      onClose={handleClose}
      onOpenView={onOpenView}
      pending={current.pending}
      onShowAll={onShowAll ? handleShowAll : undefined}
    />
  );
}
