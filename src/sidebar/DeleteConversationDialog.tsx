// The confirmation shown before a chat is deleted for good: a title, a line
// saying it cannot be undone, and Cancel / Delete. Focus starts on Cancel;
// Escape and a click outside cancel.

import { useId } from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";

export function DeleteConversationDialog({
  onConfirm,
  onCancel,
}: {
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const t = useT();
  const titleId = useId();
  const bodyId = useId();
  useEscape(true, (e) => {
    e.preventDefault();
    onCancel();
  });
  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={onCancel}>
      <div
        className="modal confirm-dialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={bodyId}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <h2 id={titleId} className="confirm-dialog-title">
          {t.sidebar.deleteDialogTitle}
        </h2>
        <p id={bodyId} className="confirm-dialog-body">
          {t.sidebar.deleteDialogBody}
        </p>
        <div className="modal-actions">
          <button type="button" className="btn confirm-dialog-cancel" autoFocus onClick={onCancel}>
            {t.app.cancel}
          </button>
          <button type="button" className="btn btn-danger confirm-dialog-confirm" onClick={onConfirm}>
            {t.sidebar.deleteConfirm}
          </button>
        </div>
      </div>
    </div>
  );
}
