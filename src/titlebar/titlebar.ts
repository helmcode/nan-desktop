// The macOS title bar. The window draws no native title there: the page runs
// up to the top edge with the traffic lights over the sidebar, so the page
// moves the window when its top strip is dragged and zooms it on a double
// click, as a native title bar does.

/// Height of the strip that acts as the title bar, in CSS pixels. The
/// sidebar header and the chat header are this tall on macOS.
export const TITLEBAR_HEIGHT = 52;

/// Class on <html> while the page draws the title bar itself.
export const OVERLAY_CLASS = "titlebar-overlay";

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

export function usesOverlayTitlebar(userAgent: string): boolean {
  return /Mac/i.test(userAgent);
}

/// "drag" for a press on a plain part of the strip, "zoom" for a double
/// click there, null for anything else.
export function titlebarAction(press: TitlebarPress): "drag" | "zoom" | null {
  if (press.button !== 0 || press.clientY >= TITLEBAR_HEIGHT) return null;
  if (!(press.target instanceof Element) || press.target.closest(NO_DRAG)) return null;
  return press.detail === 2 ? "zoom" : "drag";
}

/// Marks the page and wires the strip, on macOS only.
export function installTitlebar(doc: Document, userAgent: string, controls: WindowControls): void {
  if (!usesOverlayTitlebar(userAgent)) return;
  doc.documentElement.classList.add(OVERLAY_CLASS);
  doc.addEventListener("mousedown", (event) => {
    const action = titlebarAction(event);
    if (action === "drag") controls.drag();
    else if (action === "zoom") controls.zoom();
  });
}
