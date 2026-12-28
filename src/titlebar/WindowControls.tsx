// The window buttons Windows and Linux draw themselves: the window has no
// native title there, so the page keeps minimize, maximize/restore and close
// at the right of its 52px strip. Real buttons (the keyboard reaches them,
// the focus ring stays visible) whose label and icon follow the window's
// real state, read on mount and on every resize so a change made outside
// (a window manager shortcut, a double click on a strip) shows up here too.
// Close goes through the window's close path, never window.destroy.

import { useEffect, useState } from "react";
import { IconMinus, IconWindowMaximize, IconWindowRestore, IconX } from "../icons";
import { useT } from "../i18n";
import { windowCommands } from "./api";
import { overlayPlatform, type OverlayPlatform, type WindowCommands } from "./titlebar";

const GLYPH = 12;

/// Windows and Linux draw the buttons; macOS keeps its traffic lights.
const drawsWindowButtons = (platform: OverlayPlatform | null): platform is OverlayPlatform =>
  platform === "windows" || platform === "linux";

export function WindowControls({
  platform = overlayPlatform(navigator.userAgent),
  commands = windowCommands,
}: {
  platform?: OverlayPlatform | null;
  commands?: WindowCommands;
} = {}) {
  const t = useT();
  const drawn = drawsWindowButtons(platform);
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!drawn) return;
    let live = true;
    let stop: (() => void) | undefined;
    // A destroyed window rejects these: the buttons simply keep their last
    // state instead of surfacing an unhandled rejection.
    const sync = () => {
      void commands.isMaximized().then(
        (value) => {
          if (live) setMaximized(value);
        },
        () => {},
      );
    };
    sync();
    void commands.onResized(sync).then(
      (unlisten) => {
        if (live) stop = unlisten;
        else unlisten();
      },
      () => {},
    );
    return () => {
      live = false;
      stop?.();
    };
  }, [drawn, commands]);

  if (!drawn) return null;

  const maximizeLabel = maximized ? t.titlebar.restore : t.titlebar.maximize;
  return (
    <div
      className={`window-controls window-controls-${platform}`}
      role="group"
      aria-label={t.titlebar.controls}
    >
      <button
        type="button"
        className="window-control"
        aria-label={t.titlebar.minimize}
        title={t.titlebar.minimize}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => void commands.minimize()}
      >
        <IconMinus size={GLYPH} />
      </button>
      <button
        type="button"
        className="window-control window-control-maximize"
        aria-label={maximizeLabel}
        title={maximizeLabel}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => void commands.toggleMaximize()}
      >
        {maximized ? <IconWindowRestore size={GLYPH} /> : <IconWindowMaximize size={GLYPH} />}
      </button>
      <button
        type="button"
        className="window-control window-control-close"
        aria-label={t.titlebar.close}
        title={t.titlebar.close}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => void commands.close()}
      >
        <IconX size={GLYPH} />
      </button>
    </div>
  );
}
