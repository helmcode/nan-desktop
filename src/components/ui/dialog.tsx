// shadcn/ui dialog adapted to the desktop theme and Escape stack.
import type { ComponentProps } from "react";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import { useEscape } from "../../escapeLayers";
import "./dialog.css";

export const Dialog = DialogPrimitive.Root;
export const DialogTrigger = DialogPrimitive.Trigger;
export const DialogClose = DialogPrimitive.Close;
export const DialogTitle = DialogPrimitive.Title;

export function DialogContent({ className = "", children, dismiss, ...props }:
  ComponentProps<typeof DialogPrimitive.Content> & { dismiss: () => void }) {
  useEscape(true, event => { event.preventDefault(); dismiss(); });
  return <DialogPrimitive.Portal>
    <DialogPrimitive.Overlay data-slot="dialog-overlay" className="modal-backdrop" />
    <DialogPrimitive.Content data-slot="dialog-content" className={"modal ui-dialog " + className}
      aria-describedby={undefined} onEscapeKeyDown={event => event.preventDefault()} {...props}>
      {children}
    </DialogPrimitive.Content>
  </DialogPrimitive.Portal>;
}

export function DialogFooter(props: ComponentProps<"div">) {
  return <div data-slot="dialog-footer" className="modal-actions" {...props} />;
}
