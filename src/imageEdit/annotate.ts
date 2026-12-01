// Region tools of the chat's image edit mode: the brush and the rectangle
// mark WHERE an edit applies. The marks live on an overlay layer above the
// base image (never baked into it); on submit they are composited onto a
// COPY of the base, which is sent as a second image next to the untouched
// base, with a fixed instruction suffix that points the model at the
// magenta area.
//
// Every brush stroke and every rectangle is one MARK, kept in the order it
// was drawn, so "Undo" (and Cmd/Ctrl+Z) removes only the last one.
//
// Everything here is pure (or takes its canvas context as an argument) so
// the tool state machine and the compositing are unit-tested apart from the
// component. Coordinates are always in the base image's own pixels.

/// The mark colour (magenta): rare in photos, easy for the model to spot.
export const MARK_COLOR = "#ff00ff";
/// Brush strokes are painted semi-transparent so the user still sees what
/// is underneath; the model reads the tint.
export const BRUSH_ALPHA = 0.4;
/// Brush diameter and rectangle outline, in SCREEN pixels at the time of
/// drawing (converted to image pixels with the current zoom).
export const BRUSH_SCREEN_PX = 24;
export const RECT_SCREEN_PX = 3;
/// A rectangle smaller than this (image pixels, either side) is a click,
/// not a drag: it adds no mark.
export const MIN_RECT_PX = 2;

export type Tool = "brush" | "rect";

export interface Point {
  x: number;
  y: number;
}

export interface Stroke {
  kind: "stroke";
  points: Point[];
  /// Line width in image pixels.
  width: number;
}

export interface Rect {
  kind: "rect";
  x: number;
  y: number;
  w: number;
  h: number;
  /// Outline width in image pixels.
  width: number;
}

export type Mark = Stroke | Rect;

/// The marks in the order they were drawn (the last one is what Undo
/// removes).
export type Marks = readonly Mark[];

type Drag = { kind: "brush" } | { kind: "rect"; origin: Point; width: number; added: boolean };

export interface ToolState {
  /// The one active tool, or none (the image is view-only).
  tool: Tool | null;
  marks: Marks;
  drag: Drag | null;
  /// The marks "Clear marks" (or Esc) removed, so one Undo brings them all
  /// back; forgotten as soon as a new mark is drawn.
  cleared: Marks | null;
}

export type ToolAction =
  /// Toolbar button: picking the active tool again turns it off.
  | { type: "select"; tool: Tool }
  /// Pointer down / move / up on the overlay, in image pixels. `scale` is
  /// image pixels per screen pixel (sizes follow the zoom).
  | { type: "down"; point: Point; scale: number }
  | { type: "move"; point: Point }
  | { type: "up" }
  /// "Undo" / Cmd+Z / Ctrl+Z: only the last mark goes (or, right after a
  /// clear, every cleared mark comes back).
  | { type: "undo" }
  /// "Clear marks": every mark goes (undoable), the tool stays.
  | { type: "clear" }
  /// The base image changed: everything goes, no tool active.
  | { type: "reset" };

export const EMPTY_MARKS: Marks = [];
export const INITIAL_TOOL_STATE: ToolState = { tool: null, marks: EMPTY_MARKS, drag: null, cleared: null };

/// Whether Undo has anything to do.
export function canUndo(state: ToolState): boolean {
  return state.marks.length > 0 || (state.cleared?.length ?? 0) > 0;
}

export function hasMarks(marks: Marks): boolean {
  return marks.length > 0;
}

/// The rectangle spanned by two corners, in any drag direction.
export function rectFrom(a: Point, b: Point, width: number): Rect {
  return {
    kind: "rect",
    x: Math.min(a.x, b.x),
    y: Math.min(a.y, b.y),
    w: Math.abs(a.x - b.x),
    h: Math.abs(a.y - b.y),
    width,
  };
}

/// Whether a key event is the platform's undo shortcut (Cmd+Z on macOS,
/// Ctrl+Z elsewhere; either is accepted, never with Shift: that is redo).
export function isUndoKey(e: {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}): boolean {
  return e.key.toLowerCase() === "z" && (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey;
}

export function toolReducer(state: ToolState, action: ToolAction): ToolState {
  switch (action.type) {
    case "select":
      return { ...state, tool: state.tool === action.tool ? null : action.tool, drag: null };
    case "undo":
      if (state.marks.length === 0) {
        return state.cleared && state.cleared.length > 0
          ? { ...state, marks: state.cleared, cleared: null, drag: null }
          : state;
      }
      return { ...state, marks: state.marks.slice(0, -1), drag: null };
    case "clear":
      if (state.marks.length === 0) return state;
      return { ...state, marks: EMPTY_MARKS, drag: null, cleared: state.marks };
    case "reset":
      return INITIAL_TOOL_STATE;
    case "up":
      return state.drag ? { ...state, drag: null } : state;
    case "down": {
      if (state.tool === "brush") {
        const stroke: Stroke = { kind: "stroke", points: [action.point], width: BRUSH_SCREEN_PX * action.scale };
        return { ...state, marks: [...state.marks, stroke], drag: { kind: "brush" }, cleared: null };
      }
      if (state.tool === "rect") {
        // The rectangle becomes a mark once the drag has a real size.
        return {
          ...state,
          drag: { kind: "rect", origin: action.point, width: RECT_SCREEN_PX * action.scale, added: false },
        };
      }
      return state;
    }
    case "move": {
      const drag = state.drag;
      if (!drag) return state;
      if (drag.kind === "brush") {
        const last = state.marks[state.marks.length - 1];
        if (!last || last.kind !== "stroke") return state;
        const tail = last.points[last.points.length - 1];
        if (tail && tail.x === action.point.x && tail.y === action.point.y) return state;
        const grown: Stroke = { ...last, points: [...last.points, action.point] };
        return { ...state, marks: [...state.marks.slice(0, -1), grown] };
      }
      const rect = rectFrom(drag.origin, action.point, drag.width);
      if (rect.w < MIN_RECT_PX || rect.h < MIN_RECT_PX) return state;
      // The first real size adds the mark; later moves resize it.
      const kept = drag.added ? state.marks.slice(0, -1) : state.marks;
      return { ...state, marks: [...kept, rect], drag: { ...drag, added: true }, cleared: null };
    }
  }
}

/// A screen point on the overlay element (client coordinates) in image
/// pixels, clamped to the image. Returns the point and the scale (image
/// pixels per screen pixel), or null while the overlay has no size.
export function toImagePoint(
  client: Point,
  box: { left: number; top: number; width: number; height: number },
  natural: { width: number; height: number },
): { point: Point; scale: number } | null {
  if (box.width <= 0 || box.height <= 0 || natural.width <= 0 || natural.height <= 0) return null;
  const scale = natural.width / box.width;
  const clamp = (v: number, max: number) => Math.min(Math.max(v, 0), max);
  return {
    point: {
      x: clamp((client.x - box.left) * scale, natural.width),
      y: clamp((client.y - box.top) * (natural.height / box.height), natural.height),
    },
    scale,
  };
}

/// The subset of CanvasRenderingContext2D the painting uses (a recording
/// fake in tests, the real 2D context in the app).
export interface PaintContext {
  globalAlpha: number;
  strokeStyle: string | CanvasGradient | CanvasPattern;
  lineWidth: number;
  lineCap: CanvasLineCap;
  lineJoin: CanvasLineJoin;
  save(): void;
  restore(): void;
  beginPath(): void;
  moveTo(x: number, y: number): void;
  lineTo(x: number, y: number): void;
  stroke(): void;
  strokeRect(x: number, y: number, w: number, h: number): void;
  drawImage(image: CanvasImageSource, dx: number, dy: number, dw: number, dh: number): void;
}

/// Paint the marks: brush strokes as ONE path per line width (a single
/// stroke() call fills overlaps once, so the tint stays even), then the
/// rectangle outlines at full strength.
export function paintMarks(ctx: PaintContext, marks: Marks): void {
  const strokes = marks.filter((mark): mark is Stroke => mark.kind === "stroke");
  const rects = marks.filter((mark): mark is Rect => mark.kind === "rect");
  if (strokes.length > 0) {
    ctx.save();
    ctx.globalAlpha = BRUSH_ALPHA;
    ctx.strokeStyle = MARK_COLOR;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    const widths = [...new Set(strokes.map((stroke) => stroke.width))];
    for (const width of widths) {
      ctx.beginPath();
      for (const stroke of strokes) {
        if (stroke.width !== width || stroke.points.length === 0) continue;
        const [first, ...rest] = stroke.points;
        ctx.moveTo(first.x, first.y);
        // A click is a dot: a tiny segment so the round cap shows.
        if (rest.length === 0) ctx.lineTo(first.x + 0.01, first.y);
        for (const point of rest) ctx.lineTo(point.x, point.y);
      }
      ctx.lineWidth = width;
      ctx.stroke();
    }
    ctx.restore();
  }
  for (const { x, y, w, h, width } of rects) {
    ctx.save();
    ctx.globalAlpha = 1;
    ctx.strokeStyle = MARK_COLOR;
    ctx.lineWidth = width;
    ctx.lineJoin = "miter";
    ctx.strokeRect(x, y, w, h);
    ctx.restore();
  }
}

/// The annotated copy: the base at its own size, then the marks on top.
export function composeAnnotated(
  ctx: PaintContext,
  base: CanvasImageSource,
  size: { width: number; height: number },
  marks: Marks,
): void {
  ctx.drawImage(base, 0, 0, size.width, size.height);
  paintMarks(ctx, marks);
}

/// The instruction sent with an annotated edit: the user's own words first,
/// then the fixed pointer to the marked area.
export function annotatedInstruction(text: string, suffix: string): string {
  return `${text.trim()}\n\n${suffix}`;
}

/// Characters the suffix (and its separator) takes from the instruction cap.
export function reservedForSuffix(suffix: string): number {
  return [...suffix].length + 2;
}

/// Longest side of the rendered marked copy, in pixels. The image bridge
/// takes at most 4 MiB per image (`nan-images-bridge` MAX_EDIT_IMAGE_BYTES)
/// and the core shrinks anything larger to a 2048 px long side anyway, so
/// the copy is drawn at that size: a 24 MP phone photo would otherwise make
/// a 30-50 MB PNG (refused by the core's 20 MB cap, and slow over IPC).
export const MAX_ANNOTATION_SIDE = 2048;

/// The canvas size of the marked copy of an image of `size`: its long side
/// at most `maxSide`, aspect kept, never upscaled. `scale` maps image
/// pixels (where the marks live) to canvas pixels.
export function annotationCanvasSize(
  size: { width: number; height: number },
  maxSide = MAX_ANNOTATION_SIDE,
): { width: number; height: number; scale: number } {
  const long = Math.max(size.width, size.height);
  const scale = long > maxSide ? maxSide / long : 1;
  return {
    width: Math.max(1, Math.round(size.width * scale)),
    height: Math.max(1, Math.round(size.height * scale)),
    scale,
  };
}

/// Render the annotated copy of `src` (asset URL of the base) as PNG and
/// return its base64 (no data: prefix), at most [`MAX_ANNOTATION_SIDE`] on
/// its long side (`size` is the base's natural size; the marks are in its
/// pixels and are scaled with it). The image is loaded with CORS so the
/// canvas stays readable (the asset protocol answers with the window origin).
export async function renderAnnotatedPng(
  src: string,
  size: { width: number; height: number },
  marks: Marks,
): Promise<string> {
  const image = new Image();
  image.crossOrigin = "anonymous";
  image.src = src;
  await image.decode();
  const target = annotationCanvasSize(size);
  const canvas = document.createElement("canvas");
  canvas.width = target.width;
  canvas.height = target.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("protocol");
  ctx.scale(target.scale, target.scale);
  composeAnnotated(ctx, image, size, marks);
  const url = canvas.toDataURL("image/png");
  const comma = url.indexOf(",");
  if (!url.startsWith("data:image/png") || comma < 0) throw new Error("protocol");
  return url.slice(comma + 1);
}
