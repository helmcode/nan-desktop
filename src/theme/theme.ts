// Color theme. The user picks a preference (follow the system, light or
// dark; the system is the default) that lives in localStorage. The resolved
// theme is applied as `data-theme` on <html>, which is what theme.css keys
// the light palette on.

export type Theme = "dark" | "light";
export type ThemePreference = "system" | Theme;

export const THEME_PREFERENCES: ThemePreference[] = ["system", "light", "dark"];
export const DEFAULT_PREFERENCE: ThemePreference = "system";
export const THEME_STORAGE_KEY = "helmcode.theme";

const LIGHT_QUERY = "(prefers-color-scheme: light)";

function isPreference(value: unknown): value is ThemePreference {
  return value === "system" || value === "light" || value === "dark";
}

/// The stored preference, or the system default (also on a corrupted value
/// or unavailable storage).
export function storedPreference(storage: Pick<Storage, "getItem"> = window.localStorage): ThemePreference {
  try {
    const value = storage.getItem(THEME_STORAGE_KEY);
    return isPreference(value) ? value : DEFAULT_PREFERENCE;
  } catch {
    return DEFAULT_PREFERENCE;
  }
}

export function persistPreference(
  preference: ThemePreference,
  storage: Pick<Storage, "setItem"> = window.localStorage,
): void {
  try {
    storage.setItem(THEME_STORAGE_KEY, preference);
  } catch {
    // Storage unavailable: the choice holds for this session only.
  }
}

/// The operating system's appearance; dark when it cannot be asked.
export function systemTheme(): Theme {
  if (typeof window.matchMedia !== "function") return "dark";
  return window.matchMedia(LIGHT_QUERY).matches ? "light" : "dark";
}

export function resolveTheme(preference: ThemePreference, system: Theme): Theme {
  return preference === "system" ? system : preference;
}

/// Marks the document with the theme so the stylesheet and native controls
/// (scrollbars, form fields) follow it.
export function applyTheme(theme: Theme, root: HTMLElement = document.documentElement): void {
  root.dataset.theme = theme;
  root.style.colorScheme = theme;
}

export function applyPreference(preference: ThemePreference): void {
  applyTheme(resolveTheme(preference, systemTheme()));
}

/// Re-applies the system theme whenever the OS appearance changes and the
/// stored preference is "system". Returns the function that stops watching.
export function watchSystemTheme(): () => void {
  if (typeof window.matchMedia !== "function") return () => undefined;
  const media = window.matchMedia(LIGHT_QUERY);
  const onChange = () => {
    if (storedPreference() === "system") applyPreference("system");
  };
  media.addEventListener("change", onChange);
  return () => media.removeEventListener("change", onChange);
}
