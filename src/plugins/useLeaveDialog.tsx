// Asks before losing what the user wrote on a screen of a plugin.

import { useCallback, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { ConfirmDialog } from "../video/ConfirmDialog";
import { usePluginStrings } from "./strings";
import { useAskToLeave } from "./useAskToLeave";

const stay = (): void => undefined;

/** While there is `work` to lose, leaving asks first; while it is `busy`,
 *  the screen stays. Returns the question, if it is being asked, and what
 *  runs `go` through it. */
export function useLeaveDialog(
  work: boolean,
  busy: boolean,
  { title, body }: { title: string; body: string },
): [ReactElement | null, (go: () => void) => void] {
  const p = usePluginStrings();
  const [leaving, setLeaving] = useState<(() => void) | null>(null);
  const ask = useCallback((go: () => void) => setLeaving(() => go), []);
  const guard = busy ? stay : work ? ask : null;
  useAskToLeave(guard);
  const dialog =
    leaving &&
    createPortal(
      <ConfirmDialog
        title={title}
        body={body}
        confirmLabel={p.form.leaveConfirm}
        onCancel={() => setLeaving(null)}
        onConfirm={() => {
          setLeaving(null);
          leaving();
        }}
      />,
      document.body,
    );
  return [dialog, guard ?? ((go) => go())];
}
