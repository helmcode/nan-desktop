// Locale persistence. English is the default; a missing stored locale means
// the first-run language screen has not been completed yet (S19).

export type Locale = "en" | "es";

export const LOCALES: Locale[] = ["en", "es"];
export const DEFAULT_LOCALE: Locale = "en";
export const LOCALE_STORAGE_KEY = "helmcode.locale";
/// Fired after a new locale is stored, for surfaces outside the app's i18n
/// context (the window buttons mount on their own root).
export const LOCALE_EVENT = "helmcode:locale";

/// Listen for a stored language change. Returns the unsubscriber.
export function subscribeLocale(listener: () => void): () => void {
  window.addEventListener(LOCALE_EVENT, listener);
  return () => window.removeEventListener(LOCALE_EVENT, listener);
}

/// A choice made while storage was unavailable holds for the session only.
let sessionLocale: Locale | null = null;

/// The locale the app is using now.
export function currentLocale(): Locale {
  return sessionLocale ?? storedLocale() ?? DEFAULT_LOCALE;
}

export function isLocale(value: unknown): value is Locale {
  return value === "en" || value === "es";
}

/// The stored locale, or null on first run (or a corrupted value).
export function storedLocale(storage: Pick<Storage, "getItem"> = window.localStorage): Locale | null {
  try {
    const value = storage.getItem(LOCALE_STORAGE_KEY);
    return isLocale(value) ? value : null;
  } catch {
    return null;
  }
}

export function persistLocale(
  locale: Locale,
  storage: Pick<Storage, "setItem"> = window.localStorage,
): void {
  sessionLocale = locale;
  try {
    storage.setItem(LOCALE_STORAGE_KEY, locale);
  } catch {
    // Storage unavailable: the choice holds for this session only.
  }
  window.dispatchEvent(new Event(LOCALE_EVENT));
}
