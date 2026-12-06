import React from "react";
import App from "./App";
import { startApp } from "./ErrorBoundary";
import { I18nProvider } from "./i18n";
import { applyPreference, storedPreference, watchSystemTheme } from "./theme/theme";
import "./theme/theme.css";

// The stored theme is applied before the first render so the window never
// flashes the other palette, and follows the OS while set to "system".
applyPreference(storedPreference());
watchSystemTheme();

// R19-A: the app runs under a root error boundary and a window crash guard,
// so a crash shows a recovery screen instead of a black window.
startApp(document.getElementById("root") as HTMLElement, () => (
  <React.StrictMode>
    <I18nProvider>
      <App />
    </I18nProvider>
  </React.StrictMode>
));
