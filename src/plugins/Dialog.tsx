// The frame of the plugin dialogs: title, close button, trapped focus and
// Escape.

import { useId, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useDialogFocus } from "../components/useDialogFocus";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconX } from "../icons";

export function Dialog({
  title,
  busy,
  onClose,
  children,
}: {
  title: string;
  /** Work is under way: the dialog stays open. */
  busy: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const titleId = useId();
  const dialog = useDialogFocus<HTMLDivElement>(undefined, busy);
  useEscape(true, (e) => {
    e.preventDefault();
    if (!busy) onClose();
  });
  return createPortal(
    <div className="modal-backdrop" role="presentation">
      <div ref={dialog} className="modal plugin-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="connector-dialog-head">
          <h2 id={titleId}>{title}</h2>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            aria-label={t.app.cancel}
            onClick={onClose}
            disabled={busy}
          >
            <IconX size={16} />
          </button>
        </div>
        {children}
      </div>
    </div>,
    document.body,
  );
}
