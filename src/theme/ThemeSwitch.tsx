// Segmented switch in the account menu: follow the system, light or dark.

import type { ReactNode } from "react";
import { useI18n } from "../i18n";
import { THEME_PREFERENCES, type ThemePreference } from "./theme";
import { useTheme } from "./useTheme";

function ThemeIcon({ children }: { children: ReactNode }) {
  return (
    <svg
      width={15}
      height={15}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

const ICONS: Record<ThemePreference, ReactNode> = {
  system: (
    <ThemeIcon>
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M8 20h8M12 16v4" />
    </ThemeIcon>
  ),
  light: (
    <ThemeIcon>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41" />
    </ThemeIcon>
  ),
  dark: (
    <ThemeIcon>
      <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
    </ThemeIcon>
  ),
};

export function ThemeSwitch() {
  const { t } = useI18n();
  const { preference, setPreference } = useTheme();
  return (
    <div className="theme-row">
      <span className="ws-menu-text" aria-hidden="true">
        {t.userMenu.theme.label}
      </span>
      <div
        className="theme-switch"
        role="group"
        aria-label={t.userMenu.theme.label}
      >
        {THEME_PREFERENCES.map((id) => (
          <button
            key={id}
            type="button"
            role="menuitemradio"
            aria-checked={preference === id}
            aria-label={t.userMenu.theme[id]}
            title={t.userMenu.theme[id]}
            className="theme-switch-option"
            onClick={() => setPreference(id)}
          >
            {ICONS[id]}
          </button>
        ))}
      </div>
    </div>
  );
}
