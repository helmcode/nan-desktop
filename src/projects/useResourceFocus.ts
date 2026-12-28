import { useLayoutEffect, useRef } from "react";

// Opening a resource unmounts the chat, so its original trigger no longer exists.
export function useResourceFocus(view: string) {
  const trigger = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (view === "chat" && trigger.current) {
      document.querySelector<HTMLElement>(trigger.current)?.focus();
    }
    if (view !== "projects") trigger.current = null;
  }, [view]);
  return trigger;
}
