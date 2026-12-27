// Width of the preview pane, as the share of the chat area it takes. The
// user sets it by dragging the divider; it is kept in localStorage across
// launches and shared by every conversation.

export const PREVIEW_WIDTH_STORAGE_KEY = "helmcode.previewWidth";
export const DEFAULT_PREVIEW_RATIO = 0.65;
/// Keep in step with `.chat-area.with-preview` in preview.css.
export const MIN_PREVIEW_PX = 320;
export const MIN_CHAT_PX = 360;

function isRatio(value: number): boolean {
  return Number.isFinite(value) && value > 0 && value < 1;
}

/// The ratio clamped so the pane and the chat both keep their minimum widths
/// inside an area `areaWidth` pixels wide. When both cannot fit, the pane
/// keeps its minimum.
export function clampPreviewRatio(ratio: number, areaWidth: number): number {
  if (!(areaWidth > 0)) return ratio;
  const min = MIN_PREVIEW_PX / areaWidth;
  const max = (areaWidth - MIN_CHAT_PX) / areaWidth;
  return Math.max(min, Math.min(ratio, max));
}

/// The share of the area to the right of the pointer, clamped.
export function ratioFromPointer(area: { left: number; width: number }, clientX: number): number {
  return clampPreviewRatio((area.left + area.width - clientX) / area.width, area.width);
}

export function readPreviewRatio(storage: Pick<Storage, "getItem"> = window.localStorage): number {
  try {
    const raw = storage.getItem(PREVIEW_WIDTH_STORAGE_KEY);
    const value = raw === null ? NaN : Number(raw);
    return isRatio(value) ? value : DEFAULT_PREVIEW_RATIO;
  } catch {
    return DEFAULT_PREVIEW_RATIO;
  }
}

export function writePreviewRatio(ratio: number, storage: Pick<Storage, "setItem"> = window.localStorage): void {
  try {
    storage.setItem(PREVIEW_WIDTH_STORAGE_KEY, String(Math.round(ratio * 1000) / 1000));
  } catch {
    // Storage unavailable: the width holds for this session only.
  }
}
