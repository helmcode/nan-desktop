// The frame of the plugin dialogs: title, close button, trapped focus and
// Escape. Closing it asks first while it has something written.

import { useId, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useDialogFocus } from "../components/useDialogFocus";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconX } from "../icons";
import { Confirm } from "./Confirm";
import { usePluginStrings } from "./strings";

export function Dialog({
  title,
  busy,
  written = false,
  onClose,
  children,
}: {
  title: string;
  /** Work is under way: the dialog stays open. */
  busy: boolean;
  /** Closing loses something the user has not saved. */
  written?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const p = usePluginStrings();
  const [asking, setAsking] = useState(false);
  const close = (): void => (written ? setAsking(true) : onClose());
  const titleId = useId();
  const dialog = useDialogFocus<HTMLDivElement>(undefined, busy);
  useEscape(true, (e) => {
    e.preventDefault();
    if (!busy) close();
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
            onClick={close}
            disabled={busy}
          >
            <IconX size={16} />
          </button>
        </div>
        {children}
        {asking && (
          <Confirm
            title={p.closeDialog.title}
            body={p.closeDialog.body}
            confirmLabel={p.closeDialog.confirm}
            onCancel={() => setAsking(false)}
            onConfirm={onClose}
          />
        )}
      </div>
    </div>,
    document.body,
  );
}
