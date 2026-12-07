// The composer's "Intelligence level" button. It opens a slider over the
// chat models, fastest on the left and smartest on the right, with the
// level on top and the picked model's name in small print below. Escape or
// a click outside closes it; focus goes back to the button on Escape.

import { useCallback, useId, useRef, useState, type CSSProperties } from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconChevronDown } from "../icons";
import { levelsFor, rankModels } from "./intelligence";
import { useOutsideClose } from "./useOutsideClose";
import "./intelligence.css";

export function IntelligencePicker({
  models,
  value,
  onChange,
}: {
  /** The chat models the server offers, in any order. */
  models: readonly string[];
  /** The selected model id. */
  value: string;
  onChange: (model: string) => void;
}) {
  const t = useT();
  const s = t.intelligence;
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const panelId = useId();

  const ranked = rankModels(models.length > 0 ? models : [value]);
  const levels = levelsFor(ranked.length);
  const index = Math.max(0, ranked.indexOf(value));
  const level = s.levels[levels[index] ?? "medium"];
  const max = Math.max(0, ranked.length - 1);
  const fill = max === 0 ? 50 : (index / max) * 100;

  const close = useCallback(() => setOpen(false), []);
  useOutsideClose(open, rootRef, close);
  useEscape(open, (e) => {
    e.preventDefault();
    setOpen(false);
    buttonRef.current?.focus();
  });

  return (
    <div className="intelligence" ref={rootRef}>
      <button
        ref={buttonRef}
        type="button"
        className="intelligence-btn"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        title={`${level} · ${ranked[index] ?? value}`}
        onClick={() => setOpen((v) => !v)}
      >
        <span>{s.button}</span>
        <IconChevronDown size={14} />
      </button>
      {open && (
        <div id={panelId} className="intelligence-pop" role="dialog" aria-label={s.label}>
          <p className="intelligence-level" aria-hidden="true">
            {level}
          </p>
          <input
            type="range"
            className="intelligence-slider"
            min={0}
            max={max}
            step={1}
            value={index}
            autoFocus
            aria-label={s.label}
            aria-valuetext={`${level}, ${ranked[index] ?? value}`}
            style={{ "--fill": `${fill}%` } as CSSProperties}
            onChange={(e) => {
              const next = ranked[Number(e.currentTarget.value)];
              if (next !== undefined) onChange(next);
            }}
          />
          <div className="intelligence-ends" aria-hidden="true">
            <span>{s.faster}</span>
            <span>{s.smarter}</span>
          </div>
          <p className="intelligence-model">{ranked[index] ?? value}</p>
        </div>
      )}
    </div>
  );
}
