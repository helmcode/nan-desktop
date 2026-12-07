import { useCallback, useState } from "react";
import { readSidebarPrefs, writeSidebarPrefs, type SidebarPrefs } from "./sidebarPrefs";

/// The sidebar layout and its two toggles; each change is persisted.
export function useSidebarPrefs(): SidebarPrefs & { toggleCollapsed: () => void; toggleRecents: () => void } {
  const [prefs, setPrefs] = useState<SidebarPrefs>(() => readSidebarPrefs());
  const update = useCallback((change: (current: SidebarPrefs) => SidebarPrefs) => {
    setPrefs((current) => {
      const next = change(current);
      writeSidebarPrefs(next);
      return next;
    });
  }, []);
  const toggleCollapsed = useCallback(() => update((p) => ({ ...p, collapsed: !p.collapsed })), [update]);
  const toggleRecents = useCallback(() => update((p) => ({ ...p, recentsOpen: !p.recentsOpen })), [update]);
  return { ...prefs, toggleCollapsed, toggleRecents };
}
