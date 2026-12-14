// The chat's image edit mode, docked above the composer: the region tools
// (brush, rectangle, Undo, Clear marks), the base image with the marks
// overlay, and the images of the edit (the base first, then the
// references; clicking a reference makes it the base). The instruction is
// typed in the composer below.
//
// Keys: Cmd/Ctrl+Z removes only the last mark (outside text fields, where
// it keeps undoing text, and never under a dialog such as the lightbox).
// Esc never throws work away at once: with marks it clears them first;
// with references it asks for a second Esc; otherwise it leaves.

import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { editErrorLabel } from "../copy";
import { GrantErrorCard } from "../components/GrantErrorCard";
import type { SaveImageResult } from "../components/useSaveImage";
import { ImageActions } from "./ImageActions";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconBrush, IconPlus, IconSelection, IconTrash, IconUndo, IconX } from "../icons";
import { canUndo, isUndoKey, paintMarks, toImagePoint, type Tool } from "./annotate";
import { needsFolderGrant } from "./imageEdit";
import { TOO_MANY_FOR_SERVER, type ImageEdit } from "./useImageEdit";

/// Where the image sits inside the canvas box (for the overlay) and its own
/// pixel size (the overlay's resolution).
interface Layout {
  left: number;
  top: number;
  width: number;
  height: number;
  naturalWidth: number;
  naturalHeight: number;
}

function layoutOf(img: HTMLImageElement): Layout {
  return {
    left: img.offsetLeft,
    top: img.offsetTop,
    width: img.offsetWidth,
    height: img.offsetHeight,
    naturalWidth: img.naturalWidth,
    naturalHeight: img.naturalHeight,
  };
}

function sameLayout(a: Layout | null, b: Layout): boolean {
  return (
    a !== null &&
    a.left === b.left &&
    a.top === b.top &&
    a.width === b.width &&
    a.height === b.height &&
    a.naturalWidth === b.naturalWidth &&
    a.naturalHeight === b.naturalHeight
  );
}

/// A modal dialog (the lightbox) is open over the panel.
function dialogOpen(): boolean {
  return document.querySelector('[aria-modal="true"]') !== null;
}

/// How long a first Esc with references waits for the second one.
export const ESC_CONFIRM_MS = 4000;

/// A key event inside a text field keeps the field's own Cmd/Ctrl+Z.
function inTextField(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || target.tagName === "TEXTAREA" || target.tagName === "INPUT";
}

export function ImageEditPanel({
  edit,
  onOpenSettings,
  onImageSaved,
  trayShown = false,
}: {
  edit: ImageEdit;
  onOpenSettings: () => void;
  onImageSaved?: (result: SaveImageResult) => void;
  /// The composer's tray (and its note) shows below: the panel leaves it room.
  trayShown?: boolean;
}) {
  const t = useT();
  const s = t.imageEdit;
  const { base, images, tools, dispatch, running, toolsAvailable } = edit;
  const [layout, setLayout] = useState<Layout | null>(null);
  const imageRef = useRef<HTMLImageElement | null>(null);
  const overlayRef = useRef<HTMLCanvasElement | null>(null);
  const panelRef = useRef<HTMLElement | null>(null);
  const basePath = base?.path ?? null;
  const { setNatural } = edit;

  const measure = useCallback((): void => {
    const img = imageRef.current;
    if (!img) return;
    const next = layoutOf(img);
    setLayout((prev) => (sameLayout(prev, next) ? prev : next));
    if (next.naturalWidth > 0) setNatural({ width: next.naturalWidth, height: next.naturalHeight });
  }, [setNatural]);

  useEffect(() => {
    setLayout(null);
  }, [basePath]);

  // The overlay follows the image on resizes.
  useEffect(() => {
    const img = imageRef.current;
    if (!img || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => measure());
    observer.observe(img);
    if (img.parentElement) observer.observe(img.parentElement);
    return () => observer.disconnect();
  }, [basePath, measure]);

  // Paint the marks on the overlay (never on the image itself).
  useEffect(() => {
    const canvas = overlayRef.current;
    if (!canvas || !layout) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    paintMarks(ctx, tools.marks);
  }, [tools.marks, layout]);

  // Cmd/Ctrl+Z: the last mark only.
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (!isUndoKey(e) || inTextField(e.target) || running || !canUndo(tools) || dialogOpen()) return;
      e.preventDefault();
      dispatch({ type: "undo" });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dispatch, running, tools]);

  // Esc (an inner menu or lightbox closes first): marks go first; with
  // references a second Esc confirms; then the edit mode closes.
  const [escArmed, setEscArmed] = useState(false);
  useEffect(() => {
    if (!escArmed) return;
    const timer = window.setTimeout(() => setEscArmed(false), ESC_CONFIRM_MS);
    return () => window.clearTimeout(timer);
  }, [escArmed]);
  useEscape(!running, (e) => {
    e.preventDefault();
    if (tools.marks.length > 0) {
      dispatch({ type: "clear" });
      return;
    }
    if (images.length > 1 && !escArmed) {
      setEscArmed(true);
      return;
    }
    setEscArmed(false);
    edit.exit();
  });

  const pointAt = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!layout) return null;
    return toImagePoint(
      { x: e.clientX, y: e.clientY },
      e.currentTarget.getBoundingClientRect(),
      { width: layout.naturalWidth, height: layout.naturalHeight },
    );
  };
  const onPointerDown = (e: ReactPointerEvent<HTMLCanvasElement>): void => {
    if (!tools.tool || running || e.button !== 0) return;
    const at = pointAt(e);
    if (!at) return;
    e.preventDefault();
    // Cmd/Ctrl+Z right after drawing undoes the mark, not composer text.
    panelRef.current?.focus({ preventScroll: true });
    try {
      e.currentTarget.setPointerCapture?.(e.pointerId);
    } catch {
      // No capture (synthetic pointer): the drag still works over the image.
    }
    dispatch({ type: "down", point: at.point, scale: at.scale });
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLCanvasElement>): void => {
    if (!tools.drag) return;
    const at = pointAt(e);
    if (at) dispatch({ type: "move", point: at.point });
  };
  const onPointerUp = (): void => dispatch({ type: "up" });
  const selectTool = (tool: Tool): void => {
    if (!toolsAvailable || running) return;
    dispatch({ type: "select", tool });
  };

  const problem = edit.problem;
  const errorText =
    problem?.kind === "error"
      ? problem.code === "unauthorized"
        ? t.chat.sessionExpired
        : problem.code === TOO_MANY_FOR_SERVER
          ? s.tooManyForServer
          : editErrorLabel(t, problem.code)
      : "";
  const stageText =
    edit.stage === "uploading" ? s.stageUploading : edit.stage === "saving" ? s.stageSaving : s.running;
  const busy = running || edit.preparing || edit.picking;

  return (
    <section
      className={`edit-panel${trayShown ? " tray-shown" : ""}`}
      aria-label={s.panelLabel}
      ref={panelRef}
      tabIndex={-1}
    >
      {/* Messages first, and sticky: visible even when the panel scrolls. */}
      {(escArmed || problem) && (
        <div className="edit-messages">
          {escArmed && (
            <p className="edit-note" role="status">
              {s.escAgain}
            </p>
          )}
          {problem?.kind === "error" &&
            (needsFolderGrant(problem.code) ? (
              <GrantErrorCard message={errorText} onOpenSettings={onOpenSettings} />
            ) : (
              <p className="inline-error" role="alert">
                {errorText}
              </p>
            ))}
          {problem?.kind === "rejected" && (
            <div className="inline-error" role="alert">
              {problem.files.map((file) => (
                <p key={file.name}>
                  {s.rejected(
                    file.name,
                    file.kind === "source_not_allowed" ? s.protectedFile : editErrorLabel(t, file.kind),
                  )}
                </p>
              ))}
              {problem.overflow > 0 && <p>{s.leftOut(edit.max)}</p>}
              <button type="button" className="btn btn-ghost btn-sm" onClick={edit.dismissProblem}>
                {s.dismiss}
              </button>
            </div>
          )}
        </div>
      )}
      <div className="edit-toolbar" role="toolbar" aria-label={s.toolsLabel}>
        {(
          [
            ["brush", s.toolBrush, s.toolBrushHint, <IconBrush key="i" size={16} />],
            ["rect", s.toolRegion, s.toolRegionHint, <IconSelection key="i" size={16} />],
          ] as const
        ).map(([tool, name, hint, icon]) => {
          const pressed = tools.tool === tool;
          const label = toolsAvailable ? name : s.toolUnavailable(name);
          return (
            <button
              key={tool}
              type="button"
              className={`icon-btn edit-tool${pressed ? " active" : ""}`}
              aria-pressed={toolsAvailable ? pressed : undefined}
              aria-label={label}
              title={toolsAvailable ? `${name}: ${hint}` : label}
              disabled={!base || running || !toolsAvailable}
              onClick={() => selectTool(tool)}
            >
              {icon}
            </button>
          );
        })}
        <button
          type="button"
          className="icon-btn edit-tool"
          aria-label={s.undoLabel}
          title={s.undoLabel}
          onClick={() => dispatch({ type: "undo" })}
          disabled={running || !canUndo(tools)}
        >
          <IconUndo size={16} />
        </button>
        {edit.annotated && (
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => dispatch({ type: "clear" })}
            disabled={running}
          >
            <IconTrash size={14} />
            {s.clearMarks}
          </button>
        )}
        <span className="edit-tool-hint" aria-live="polite">
          {edit.annotated
            ? s.marksActive
            : tools.tool === "brush"
              ? s.toolBrushHint
              : tools.tool === "rect"
                ? s.toolRegionHint
                : ""}
        </span>
        {base && !base.localCopy && onImageSaved && (
          <ImageActions path={base.path} onImageSaved={onImageSaved} />
        )}
      </div>

      <div className={`edit-canvas${running ? " running" : ""}`} aria-busy={running || edit.preparing}>
        {base ? (
          <>
            <img
              ref={imageRef}
              className="edit-image"
              src={convertFileSrc(base.path)}
              alt={s.canvasAlt(base.label)}
              onLoad={measure}
            />
            {/* The marks layer: same box as the image, the image's own
                resolution. Decorative for assistive tech (the tool buttons,
                Undo and "Clear marks" carry the state). */}
            {layout && layout.naturalWidth > 0 && (
              <canvas
                ref={overlayRef}
                className={`edit-overlay${tools.tool ? " drawing" : ""}`}
                data-testid="edit-overlay"
                aria-hidden="true"
                width={layout.naturalWidth}
                height={layout.naturalHeight}
                style={{ left: layout.left, top: layout.top, width: layout.width, height: layout.height }}
                onPointerDown={onPointerDown}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onPointerCancel={onPointerUp}
              />
            )}
          </>
        ) : (
          <p className="edit-note" role="status">
            {edit.preparing ? s.preparing : s.addImagesLabel}
          </p>
        )}
        {running && (
          <div className="edit-progress" role="status">
            <span className="pulse-dot" aria-hidden="true" />
            <span>
              <strong>{stageText}</strong>
              <span className="edit-progress-hint">{s.runningHint}</span>
            </span>
          </div>
        )}
      </div>

      <div className="edit-tray-head">
        <span>{edit.max > 1 ? s.imagesHint : s.baseOnlyHint}</span>
        <span>{s.count(images.length, edit.max)}</span>
      </div>
      <ul className="edit-tray" aria-label={s.imagesLabel}>
        {images.map((image, index) => {
          const isBase = index === 0;
          return (
            <li key={image.path} className={`edit-thumb${isBase ? " base" : ""}`}>
              <button
                type="button"
                className="edit-thumb-pick"
                aria-label={isBase ? s.baseImage(image.label) : s.makeBase(image.label)}
                title={isBase ? s.baseImage(image.label) : s.makeBase(image.label)}
                aria-current={isBase ? "true" : undefined}
                disabled={isBase || running}
                onClick={() => edit.makeBase(image.path)}
              >
                <img src={convertFileSrc(image.path)} alt="" />
              </button>
              {isBase && <span className="edit-thumb-badge">{s.baseBadge}</span>}
              <button
                type="button"
                className="edit-thumb-remove"
                aria-label={s.removeImage(image.label)}
                title={s.removeImage(image.label)}
                onClick={() => edit.remove(image.path)}
                disabled={running}
              >
                <IconX size={12} />
              </button>
            </li>
          );
        })}
        {images.length < edit.max && (
          <li>
            <button
              type="button"
              className="edit-thumb-add"
              onClick={() => void edit.pick()}
              disabled={busy}
              aria-busy={edit.picking}
              aria-label={s.addImagesLabel}
              title={s.addImagesLabel}
            >
              <IconPlus size={16} />
            </button>
          </li>
        )}
      </ul>

    </section>
  );
}
