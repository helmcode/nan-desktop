import {
  useCallback,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from "react";
import {
  DEFAULT_PREVIEW_RATIO,
  clampPreviewRatio,
  ratioFromPointer,
  readPreviewRatio,
  writePreviewRatio,
} from "./previewWidth";

const KEY_STEP_PX = 16;
const KEY_STEP_LARGE_PX = 64;

export type PreviewWidth = {
  /// The chat area: the grid whose second column is the pane.
  areaRef: RefObject<HTMLDivElement | null>;
  /// Sets `--preview-ratio`, which sizes the pane column (preview.css).
  areaStyle: CSSProperties;
  ratio: number;
  divider: {
    ref: (node: HTMLElement | null) => void;
    onPointerDown: (e: ReactPointerEvent<HTMLElement>) => void;
    onPointerMove: (e: ReactPointerEvent<HTMLElement>) => void;
    onPointerUp: () => void;
    onPointerCancel: () => void;
    onKeyDown: (e: ReactKeyboardEvent<HTMLElement>) => void;
    onDoubleClick: () => void;
  };
};

/// The preview pane's width and the divider's handlers. While dragging, the
/// width is written straight to the area's style so the shell does not
/// re-render on every pointer move; it is stored when the drag ends.
export function usePreviewWidth(): PreviewWidth {
  const areaRef = useRef<HTMLDivElement | null>(null);
  const [ratio, setRatio] = useState<number>(() => readPreviewRatio());
  const dragging = useRef(false);
  const live = useRef(ratio);

  const commit = useCallback((next: number) => {
    live.current = next;
    setRatio(next);
    writePreviewRatio(next);
  }, []);

  const onPointerDown = useCallback((e: ReactPointerEvent<HTMLElement>) => {
    const area = areaRef.current;
    if (e.button !== 0 || !area) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture?.(e.pointerId);
    dragging.current = true;
    area.classList.add("is-resizing");
  }, []);

  const onPointerMove = useCallback((e: ReactPointerEvent<HTMLElement>) => {
    const area = areaRef.current;
    if (!dragging.current || !area) return;
    const next = ratioFromPointer(area.getBoundingClientRect(), e.clientX);
    live.current = next;
    area.style.setProperty("--preview-ratio", String(next));
  }, []);

  const endDrag = useCallback(() => {
    if (!dragging.current) return;
    dragging.current = false;
    areaRef.current?.classList.remove("is-resizing");
    commit(live.current);
  }, [commit]);

  // Closing the pane can detach the divider before it receives pointerup.
  const dividerRef = useCallback((node: HTMLElement | null) => {
    if (!node) endDrag();
  }, [endDrag]);

  const onKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLElement>) => {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      e.preventDefault();
      const width = areaRef.current?.getBoundingClientRect().width ?? 0;
      const px = e.shiftKey ? KEY_STEP_LARGE_PX : KEY_STEP_PX;
      const step = width > 0 ? px / width : 0.02;
      // The divider moves with the arrow: left widens the pane.
      const next = live.current + (e.key === "ArrowLeft" ? step : -step);
      commit(clampPreviewRatio(next, width));
    },
    [commit],
  );

  const onDoubleClick = useCallback(() => commit(DEFAULT_PREVIEW_RATIO), [commit]);

  const areaStyle = { "--preview-ratio": String(ratio) } as CSSProperties;

  return {
    areaRef,
    areaStyle,
    ratio,
    divider: {
      ref: dividerRef,
      onPointerDown,
      onPointerMove,
      onPointerUp: endDrag,
      onPointerCancel: endDrag,
      onKeyDown,
      onDoubleClick,
    },
  };
}
