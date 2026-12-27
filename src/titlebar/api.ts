// The window commands behind the page-drawn title bar: dragging and the
// double-click zoom on every platform, plus the minimize, maximize/restore
// and close buttons Windows and Linux draw themselves (WindowControls).
// Close goes through the window's own close path, never window.destroy.

import { getCurrentWindow } from "@tauri-apps/api/window";
import type { WindowCommands, WindowControls } from "./titlebar";

export const windowControls: WindowControls = {
  drag: () => void getCurrentWindow().startDragging(),
  zoom: () => void getCurrentWindow().toggleMaximize(),
};

export const windowCommands: WindowCommands = {
  minimize: () => getCurrentWindow().minimize(),
  toggleMaximize: () => getCurrentWindow().toggleMaximize(),
  close: () => getCurrentWindow().close(),
  isMaximized: () => getCurrentWindow().isMaximized(),
  onResized: (changed) => getCurrentWindow().onResized(() => changed()),
};
