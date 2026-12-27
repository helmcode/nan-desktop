// The line between the chat and the preview pane. Dragging it, or the arrow
// keys while it has focus, change the pane's width; a double-click restores
// the default.

import { useT } from "../i18n";
import type { PreviewWidth } from "./usePreviewWidth";
import "./preview.css";

export function PreviewDivider({ width }: { width: PreviewWidth }) {
  const t = useT();
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={t.preview.resize}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(width.ratio * 100)}
      tabIndex={0}
      className="preview-divider"
      {...width.divider}
    />
  );
}
