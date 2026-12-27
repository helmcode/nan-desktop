import { useEffect, useRef, useState } from "react";

type OpenMode = "pointer" | "keyboard";
const CLOSE_DELAY_MS = 250;
const OPEN_EVENT = "submenu-open";

export function useSubmenu(disabled: boolean) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState<OpenMode | "leaving" | null>(null);

  useEffect(() => {
    if (open !== "leaving") return;
    const timer = window.setTimeout(() => setOpen(null), CLOSE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [open]);

  // Siblings share a parent menu, even when other rows separate them.
  // Listen while mounted so rapid entries also select just one flyout.
  useEffect(() => {
    const root = rootRef.current;
    const menu = root?.parentElement;
    if (!menu) return;
    const closeForSibling = (event: Event) => {
      if (event instanceof CustomEvent && event.detail !== root) setOpen(null);
    };
    menu.addEventListener(OPEN_EVENT, closeForSibling);
    return () => menu.removeEventListener(OPEN_EVENT, closeForSibling);
  }, []);

  const show = (mode: OpenMode) => {
    if (disabled) return;
    const root = rootRef.current;
    root?.parentElement?.dispatchEvent(new CustomEvent(OPEN_EVENT, { detail: root }));
    setOpen((current) => (current === "keyboard" ? current : mode));
  };

  return {
    rootRef,
    shown: disabled ? null : open,
    enter: () => show("pointer"),
    leave: () => setOpen((current) => (current === "pointer" ? "leaving" : current)),
    toggle: () => (open ? setOpen(null) : show("pointer")),
    openKeyboard: () => show("keyboard"),
    close: () => setOpen(null),
  };
}
