// The window buttons Windows and Linux draw, mounted on their OWN React root
// under <body>, outside the app tree (startApp). The window has no native
// title there, so the only close button must survive a crash in the app: the
// root boundary's recovery screen, the crash guard's `#crash-recovery` layer
// and a transiently empty #root all keep these buttons (z-index 2000).
//
// The root reads the stored language itself (there is no I18nProvider above
// it) and re-mounts when the app stores another one.

import { useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import { I18nProvider } from "../i18n";
import { DEFAULT_LOCALE, currentLocale, subscribeLocale } from "../i18n/locale";
import { WindowControls } from "./WindowControls";
import { overlayPlatform, type OverlayPlatform, type WindowCommands } from "./titlebar";

/// Id of the <div> the buttons' root mounts into (a direct <body> child).
export const WINDOW_CONTROLS_ID = "window-controls";

function ControlsRoot({
  platform,
  commands,
}: {
  platform: OverlayPlatform | null;
  commands?: WindowCommands;
}) {
  const locale = useSyncExternalStore(subscribeLocale, currentLocale, () => DEFAULT_LOCALE);
  // Keyed: a new stored language re-mounts the provider with it.
  return (
    <I18nProvider key={locale} initial={locale}>
      <WindowControls platform={platform} commands={commands} />
    </I18nProvider>
  );
}

/// Mount the buttons and follow the stored language. Returns the disposer.
/// `platform` and `commands` are injected in tests; the app uses the real
/// user agent and the Tauri window commands.
export function mountWindowControls(
  options: {
    doc?: Document;
    platform?: OverlayPlatform | null;
    commands?: WindowCommands;
  } = {},
): () => void {
  const doc = options.doc ?? document;
  let host = doc.getElementById(WINDOW_CONTROLS_ID);
  const created = !host;
  if (!host) {
    host = doc.createElement("div");
    host.id = WINDOW_CONTROLS_ID;
    doc.body.append(host);
  }
  const root = createRoot(host);
  root.render(
    <ControlsRoot
      platform={options.platform ?? overlayPlatform(navigator.userAgent)}
      commands={options.commands}
    />,
  );
  return () => {
    root.unmount();
    if (created) host.remove();
  };
}
