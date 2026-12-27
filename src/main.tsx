import React from "react";
import App from "./App";
import { startApp } from "./ErrorBoundary";
import { I18nProvider } from "./i18n";
import { applyPreference, storedPreference, watchSystemTheme } from "./theme/theme";
import "./theme/theme.css";
import { installTitlebar } from "./titlebar/titlebar";
import { windowControls } from "./titlebar/api";
import { mountWindowControls } from "./titlebar/mount";
import "./titlebar/titlebar.css";

// The stored theme is applied before the first render so the window never
// flashes the other palette, and follows the OS while set to "system".
applyPreference(storedPreference());
watchSystemTheme();

// macOS, Windows and Linux: the page draws the title bar, so it marks itself
// and moves the window when its top strip is dragged.
installTitlebar(document, navigator.userAgent, windowControls);

// Windows and Linux: the minimize, maximize/restore and close buttons the page
// draws at the strip's right (nothing on macOS). Their own root, outside the
// app tree, so a crash in the app never takes the only close button with it.
mountWindowControls();

// R19-A: the app runs under a root error boundary and a window crash guard,
// so a crash shows a recovery screen instead of a black window.
startApp(document.getElementById("root") as HTMLElement, () => (
  <React.StrictMode>
    <I18nProvider>
      <App />
    </I18nProvider>
  </React.StrictMode>
));
