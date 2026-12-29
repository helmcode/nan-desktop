import { useRef, type ReactNode } from "react";
import { Dialog, DialogContent, DialogTitle } from "../components/ui/dialog";

export function ProjectDialog({ title, busy, close, children }: {
  title: string; busy: boolean; close: () => void; children: ReactNode;
}) {
  const opener = useRef(document.activeElement);
  const dismiss = () => { if (!busy) close(); };
  return <Dialog open onOpenChange={open => { if (!open) dismiss(); }}>
    <DialogContent className="project-dialog" dismiss={dismiss}
      onCloseAutoFocus={e => {
        e.preventDefault();
        if (opener.current instanceof HTMLElement) opener.current.focus();
      }}>
      <DialogTitle>{title}</DialogTitle>
      <div inert={busy} aria-busy={busy}>{children}</div>
    </DialogContent>
  </Dialog>;
}
