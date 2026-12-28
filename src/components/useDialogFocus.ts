// The focus of a modal dialog: it starts inside, Tab stays inside, and it
// goes back to what opened the dialog on close.

import { useEffect, useRef, type RefObject } from "react";

const FOCUSABLE =
  'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), summary, [tabindex]:not(:disabled)';

/** What Tab goes through in the dialog. */
function controlsOf(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (node) =>
      node.getAttribute("tabindex") !== "-1" &&
      !node.closest("[hidden]") &&
      !node.closest("details:not([open]) > :not(summary)"),
  );
}

/** Give the returned ref to the dialog. Focus starts on `initial`, else on
 *  what has it already inside the dialog, else on its first control. */
export function useDialogFocus<T extends HTMLElement>(
  initial?: RefObject<HTMLElement | null>,
  /** The dialog is working. The focus of a control that is disabled
   *  meanwhile waits on the dialog, and goes to a control when it ends. */
  busy = false,
): RefObject<T | null> {
  const dialog = useRef<T | null>(null);
  // Read during the first render: `autoFocus` moves the focus before any effect runs.
  const opener = useRef(document.activeElement);
  useEffect(() => {
    const root = dialog.current;
    if (!root) return;
    // It holds the focus itself while every control is disabled.
    root.tabIndex = -1;
    if (initial?.current) initial.current.focus();
    else if (!root.contains(document.activeElement)) controlsOf(root)[0]?.focus();
    const onKey = (e: KeyboardEvent): void => {
      if (e.key !== "Tab") return;
      const inside = controlsOf(root);
      const [first, last] = [inside[0], inside[inside.length - 1]];
      const at = document.activeElement;
      if (!first || !last) {
        e.preventDefault();
        root.focus();
      } else if (e.shiftKey ? at === first || at === root : at === last) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      }
    };
    root.addEventListener("keydown", onKey);
    const back = opener.current;
    return () => {
      root.removeEventListener("keydown", onKey);
      if (back instanceof HTMLElement && back.isConnected) back.focus();
    };
  }, [initial]);
  useEffect(() => {
    const root = dialog.current;
    if (!root) return;
    const at = document.activeElement;
    if (busy) {
      if (!root.contains(at) || at?.matches(":disabled")) root.focus();
    } else if (at === root || !root.contains(at)) controlsOf(root)[0]?.focus();
  }, [busy]);
  return dialog;
}
