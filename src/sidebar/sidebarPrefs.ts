// Sidebar layout the user chose: collapsed to an icon rail or not, and the
// "Recents" chat list folded or not. Kept in localStorage across launches.

export type SidebarPrefs = { collapsed: boolean; recentsOpen: boolean };

export const SIDEBAR_STORAGE_KEY = "helmcode.sidebar";
export const DEFAULT_SIDEBAR_PREFS: SidebarPrefs = { collapsed: false, recentsOpen: true };

/// The stored preferences; any missing or malformed field takes its default.
export function readSidebarPrefs(storage: Pick<Storage, "getItem"> = window.localStorage): SidebarPrefs {
  try {
    const raw: unknown = JSON.parse(storage.getItem(SIDEBAR_STORAGE_KEY) ?? "null");
    if (typeof raw !== "object" || raw === null) return DEFAULT_SIDEBAR_PREFS;
    const value = raw as Partial<Record<keyof SidebarPrefs, unknown>>;
    return {
      collapsed: typeof value.collapsed === "boolean" ? value.collapsed : DEFAULT_SIDEBAR_PREFS.collapsed,
      recentsOpen: typeof value.recentsOpen === "boolean" ? value.recentsOpen : DEFAULT_SIDEBAR_PREFS.recentsOpen,
    };
  } catch {
    return DEFAULT_SIDEBAR_PREFS;
  }
}

export function writeSidebarPrefs(prefs: SidebarPrefs, storage: Pick<Storage, "setItem"> = window.localStorage): void {
  try {
    storage.setItem(SIDEBAR_STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // Storage unavailable: the layout holds for this session only.
  }
}
