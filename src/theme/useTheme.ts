import { useCallback, useState } from "react";
import { applyPreference, persistPreference, storedPreference, type ThemePreference } from "./theme";

/// The stored theme preference and a setter that applies and persists it.
export function useTheme(): { preference: ThemePreference; setPreference: (next: ThemePreference) => void } {
  const [preference, setState] = useState<ThemePreference>(() => storedPreference());
  const setPreference = useCallback((next: ThemePreference) => {
    applyPreference(next);
    persistPreference(next);
    setState(next);
  }, []);
  return { preference, setPreference };
}
