// "Expand" on a chat image: the image large, over the whole window, with
// zoom (fit to the view, then 50% to 400% in steps) and Esc / Close to go
// back. The image loads through the asset protocol; nothing is copied.

import { useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconFit, IconMinus, IconPlus, IconX } from "../icons";

/// The zoom steps after "fit", as a fraction of the image's own size.
export const ZOOM_STEPS = [0.5, 1, 2, 4] as const;

export type Zoom = "fit" | (typeof ZOOM_STEPS)[number];

/// The next zoom in (`dir` 1) or out (-1). Zooming in from "fit" goes to
/// actual size; zooming out of the smallest step goes back to "fit".
export function stepZoom(zoom: Zoom, dir: 1 | -1): Zoom {
  if (zoom === "fit") return dir > 0 ? 1 : "fit";
  const at = ZOOM_STEPS.indexOf(zoom);
  const next = at + dir;
  if (next < 0) return "fit";
  return ZOOM_STEPS[Math.min(next, ZOOM_STEPS.length - 1)];
}

export function ImageLightbox({ path, label, onClose }: { path: string; label: string; onClose: () => void }) {
  const t = useT();
  const [zoom, setZoom] = useState<Zoom>("fit");
  const [natural, setNatural] = useState<{ width: number; height: number } | null>(null);
  const closeRef = useRef<HTMLButtonElement | null>(null);
  // Focus comes back to whatever opened the lightbox.
  const openerRef = useRef<Element | null>(typeof document !== "undefined" ? document.activeElement : null);

  useEscape(true, (e) => {
    e.preventDefault();
    e.stopPropagation();
    onClose();
  });

  useEffect(() => {
    closeRef.current?.focus();
    const opener = openerRef.current;
    return () => {
      if (opener instanceof HTMLElement) opener.focus();
    };
  }, []);

  const zoomed = zoom !== "fit";
  const percent = zoom === "fit" ? null : Math.round(zoom * 100);
  const size =
    zoomed && natural ? { width: natural.width * zoom, height: natural.height * zoom } : undefined;

  return (
    <div className="lightbox" role="dialog" aria-modal="true" aria-label={t.imageEdit.lightboxLabel(label)}>
      <div className="lightbox-bar">
        <p className="lightbox-title" title={label}>
          {label}
        </p>
        <button
          type="button"
          className="icon-btn"
          aria-label={t.imageEdit.zoomOut}
          title={t.imageEdit.zoomOut}
          onClick={() => setZoom((z) => stepZoom(z, -1))}
          disabled={zoom === "fit"}
        >
          <IconMinus size={16} />
        </button>
        <span className="lightbox-zoom" aria-live="polite">
          {percent === null ? t.imageEdit.fit : t.imageEdit.zoomLevel(percent)}
        </span>
        <button
          type="button"
          className="icon-btn"
          aria-label={t.imageEdit.zoomIn}
          title={t.imageEdit.zoomIn}
          onClick={() => setZoom((z) => stepZoom(z, 1))}
          disabled={zoom === ZOOM_STEPS[ZOOM_STEPS.length - 1]}
        >
          <IconPlus size={16} />
        </button>
        <button
          type="button"
          className="icon-btn"
          aria-label={t.imageEdit.fit}
          title={t.imageEdit.fit}
          aria-pressed={zoom === "fit"}
          onClick={() => setZoom("fit")}
        >
          <IconFit size={16} />
        </button>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-pressed={zoom === 1}
          onClick={() => setZoom(1)}
        >
          {t.imageEdit.actualSize}
        </button>
        <button
          ref={closeRef}
          type="button"
          className="icon-btn"
          aria-label={t.imageEdit.close}
          title={t.imageEdit.close}
          onClick={onClose}
        >
          <IconX size={18} />
        </button>
      </div>
      <div
        className={`lightbox-stage${zoomed ? " zoomed" : ""}`}
        // A click on the empty backdrop closes, like Esc.
        onClick={(e) => {
          if (e.target === e.currentTarget) onClose();
        }}
      >
        <img
          className="lightbox-image"
          src={convertFileSrc(path)}
          alt={label}
          style={size}
          onLoad={(e) =>
            setNatural({ width: e.currentTarget.naturalWidth, height: e.currentTarget.naturalHeight })
          }
        />
      </div>
    </div>
  );
}
