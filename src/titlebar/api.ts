// The window commands behind the page-drawn macOS title bar.

import { getCurrentWindow } from "@tauri-apps/api/window";
import type { WindowControls } from "./titlebar";

export const windowControls: WindowControls = {
  drag: () => void getCurrentWindow().startDragging(),
  zoom: () => void getCurrentWindow().toggleMaximize(),
};
