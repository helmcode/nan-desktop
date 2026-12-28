// The page-drawn title bar. On macOS, Windows and Linux the window draws no
// native title: the page runs up to the top edge, so a 52px strip moves the
// window when it is dragged and zooms it on a double click, as a native
// title bar does. macOS keeps its traffic lights over the strip's left;
// Windows and Linux draw the window buttons themselves at its right
// (WindowControls.tsx).

/// Height of the strip that acts as the title bar, in CSS pixels. The
/// sidebar header and the chat header are this tall on each overlay
/// platform.
export const TITLEBAR_HEIGHT = 52;

/// Class on <html> while the page draws the title bar itself.
export const OVERLAY_CLASS = "titlebar-overlay";

export type OverlayPlatform = "macos" | "windows" | "linux";

/// Class on <html> naming the platform the overlay draws for: the
/// stylesheet keeps the traffic lights and the window buttons apart with it.
export const PLATFORM_CLASS: Record<OverlayPlatform, string> = {
  macos: "titlebar-macos",
  windows: "titlebar-windows",
  linux: "titlebar-linux",
};

/// What can be pressed in the strip without moving the window.
const NO_DRAG = [
  "button",
  "a",
  "input",
  "textarea",
  "select",
  "label",
  "summary",
  "iframe",
  "[role]",
  "[tabindex]",
  "[contenteditable]",
  ".modal-backdrop",
  ".notify-backdrop",
].join(", ");

export type TitlebarPress = {
  target: EventTarget | null;
  clientY: number;
  button: number;
  detail: number;
};

export type WindowControls = { drag: () => void; zoom: () => void };

/// The window commands behind the drawn buttons: minimize, the maximize
/// toggle the strip's double click also uses, the window's own close path,
/// and its state (read on mount and on every resize).
export type WindowCommands = {
  minimize: () => Promise<void>;
  toggleMaximize: () => Promise<void>;
  close: () => Promise<void>;
  isMaximized: () => Promise<boolean>;
  onResized: (changed: () => void) => Promise<() => void>;
};

export function overlayPlatform(userAgent: string): OverlayPlatform | null {
  if (/Mac/i.test(userAgent)) return "macos";
  if (/Windows/i.test(userAgent)) return "windows";
  if (/Linux/i.test(userAgent)) return "linux";
  return null;
}

/// "drag" for a press on a plain part of the strip, "zoom" for a double
/// click there, null for anything else.
export function titlebarAction(press: TitlebarPress): "drag" | "zoom" | null {
  if (press.button !== 0 || press.clientY >= TITLEBAR_HEIGHT) return null;
  if (!(press.target instanceof Element) || press.target.closest(NO_DRAG)) return null;
  return press.detail === 2 ? "zoom" : "drag";
}

/// Marks the page and wires the strip, on every platform it draws for.
export function installTitlebar(doc: Document, userAgent: string, controls: WindowControls): void {
  const platform = overlayPlatform(userAgent);
  if (!platform) return;
  doc.documentElement.classList.add(OVERLAY_CLASS, PLATFORM_CLASS[platform]);
  doc.addEventListener("mousedown", (event) => {
    const action = titlebarAction(event);
    if (action === "drag") controls.drag();
    else if (action === "zoom") controls.zoom();
  });
}
