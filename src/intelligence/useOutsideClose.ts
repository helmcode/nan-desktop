// Closes a popover when a mouse press lands outside its root element.

import { useEffect, type RefObject } from "react";

export function useOutsideClose(open: boolean, rootRef: RefObject<HTMLElement | null>, onClose: () => void): void {
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent): void => {
      const root = rootRef.current;
      if (root && e.target instanceof Node && !root.contains(e.target)) onClose();
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open, rootRef, onClose]);
}
