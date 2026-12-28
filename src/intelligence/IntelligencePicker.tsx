// The composer's "Intelligence level" button. Closed, it shows the selected
// level; open, it reads "Intelligence level". It opens a slider over the
// chat models, fastest on the left and smartest on the right, with the
// level on top and the model's name in small print right under it. The
// thumb follows the pointer while dragged and glides to the nearest model on
// release; arrow keys move one model at a time. Escape or a click outside closes it,
// and Escape gives focus back to the button.

import {
  useCallback,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconChevronDown } from "../icons";
import { fractionOf, levelsFor, nearestIndex, pointerFraction } from "./intelligence";
import { useOutsideClose } from "./useOutsideClose";
import "./intelligence.css";

export function IntelligencePicker({
  models,
  value,
  onChange,
  prefix,
}: {
  prefix?: string;
  /** The chat models the server offers, fastest first (see `rankModels`). */
  models: readonly string[];
  /** The selected model id. */
  value: string;
  onChange: (model: string) => void;
}) {
  const t = useT();
  const s = t.intelligence;
  const [open, setOpen] = useState(false);
  // The thumb's track fraction while dragged; null when it rests on a model.
  const [drag, setDrag] = useState<number | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const panelId = useId();

  const ranked = models.length > 0 ? models : [value];
  const count = ranked.length;
  const levels = levelsFor(count);
  const index = Math.max(0, ranked.indexOf(value));
  const position = drag ?? fractionOf(index, count);
  // While dragging, the labels preview the model the thumb would settle on.
  const shown = drag === null ? index : nearestIndex(drag, count);
  const level = s.levels[levels[shown] ?? "medium"];
  const current = s.levels[levels[index] ?? "medium"];
  const shownModel = ranked[shown] ?? value;

  const close = useCallback(() => setOpen(false), []);
  useOutsideClose(open, rootRef, close);
  useEscape(open, (e) => {
    e.preventDefault();
    setOpen(false);
    buttonRef.current?.focus();
  });
  const focusOnMount = useCallback((el: HTMLDivElement | null) => el?.focus(), []);

  const pick = (next: number): void => {
    const model = ranked[next];
    if (model !== undefined && next !== index) onChange(model);
  };
  const fractionAt = (e: ReactPointerEvent<HTMLDivElement>): number => {
    const rect = e.currentTarget.getBoundingClientRect();
    return pointerFraction(e.clientX, rect.left, rect.width);
  };
  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>): void => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    setDrag(fractionAt(e));
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>): void => {
    if (drag !== null) setDrag(fractionAt(e));
  };
  const settle = (): void => {
    if (drag === null) return;
    pick(nearestIndex(drag, count));
    setDrag(null);
  };
  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    const target: Record<string, number> = {
      ArrowLeft: index - 1,
      ArrowDown: index - 1,
      ArrowRight: index + 1,
      ArrowUp: index + 1,
      Home: 0,
      End: count - 1,
    };
    const next = target[e.key];
    if (next === undefined) return;
    e.preventDefault();
    pick(Math.min(count - 1, Math.max(0, next)));
  };

  return (
    <div className="intelligence" ref={rootRef}>
      <button
        ref={buttonRef}
        type="button"
        className="intelligence-btn"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        aria-label={`${s.button}: ${current}`}
        title={`${current} · ${ranked[index] ?? value}`}
        onClick={() => setOpen((v) => !v)}
      >
        {!open && prefix}
        <span>{open ? s.button : current}</span>
        <IconChevronDown size={14} />
      </button>
      {open && (
        <div id={panelId} className="intelligence-pop" role="dialog" aria-label={s.label}>
          <p className="intelligence-level" aria-hidden="true">
            {level}
          </p>
          <p className="intelligence-model">{shownModel}</p>
          <div
            ref={focusOnMount}
            role="slider"
            tabIndex={0}
            className={`intelligence-track${drag === null ? "" : " dragging"}`}
            aria-label={s.label}
            aria-valuemin={0}
            aria-valuemax={count - 1}
            aria-valuenow={shown}
            aria-valuetext={`${level}, ${shownModel}`}
            style={{ "--p": position } as CSSProperties}
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={settle}
            onPointerCancel={settle}
            onKeyDown={onKeyDown}
          >
            {ranked.map((id, i) => (
              <span
                key={id}
                className="intelligence-stop"
                style={{ "--stop": fractionOf(i, count) } as CSSProperties}
              />
            ))}
            <span className="intelligence-fill" />
            <span className="intelligence-thumb" />
          </div>
          <div className="intelligence-ends" aria-hidden="true">
            <span>{s.faster}</span>
            <span>{s.smarter}</span>
          </div>
        </div>
      )}
    </div>
  );
}
