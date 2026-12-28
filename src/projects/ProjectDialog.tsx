import { createPortal } from "react-dom";
import { useId, type ReactNode } from "react";
import { useDialogFocus } from "../components/useDialogFocus";
import { useEscape } from "../escapeLayers";

export function ProjectDialog({ title, busy, close, children }: {
  title: string; busy: boolean; close: () => void; children: ReactNode;
}) {
  const ref = useDialogFocus<HTMLDivElement>(undefined, busy);
  const id = useId();
  useEscape(true, e => { e.preventDefault(); if (!busy) close(); });
  return createPortal(<div className="modal-backdrop">
    <div ref={ref} className="modal project-dialog" role="dialog" aria-modal="true" aria-labelledby={id}>
      <h2 id={id}>{title}</h2>
      <div inert={busy} aria-busy={busy}>{children}</div>
    </div>
  </div>, document.body);
}
