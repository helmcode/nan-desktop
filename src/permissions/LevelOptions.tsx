// The three permission levels as a radio group of cards. Arrow keys, Home
// and End move focus; Enter, Space or a click picks the focused level
// (picking Full access opens a native confirmation, so focus alone never
// selects). While disabled the cards stay focusable and ignore picks.

import { useCallback, useId, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useT } from "../i18n";
import { IconCheck } from "../icons";
import { DEFAULT_PERMISSION_LEVEL, PERMISSION_LEVELS, type PermissionLevel } from "./api";
import "./permissions.css";

export function LevelOptions({
  value,
  disabled = false,
  busy = false,
  onSelect,
  labelledBy,
  focusOnMount = false,
  compact = false,
}: {
  value: PermissionLevel | null;
  disabled?: boolean;
  /// The level is still loading: the group is marked busy.
  busy?: boolean;
  onSelect: (level: PermissionLevel) => void;
  /// Id of the visible heading that names the group. Without it the
  /// enclosing dialog names the levels (composer popover).
  labelledBy?: string;
  /// Focus the checked level when the group appears (popover).
  focusOnMount?: boolean;
  /// Smaller cards for the composer popover.
  compact?: boolean;
}) {
  const t = useT();
  const baseId = useId();
  const tabStop = value ?? DEFAULT_PERMISSION_LEVEL;

  const focusChecked = useCallback(
    (el: HTMLDivElement | null) => {
      if (focusOnMount) el?.querySelector<HTMLButtonElement>('[role="radio"][tabindex="0"]')?.focus();
    },
    [focusOnMount],
  );

  const onKey = (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    const radios = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]'));
    const count = radios.length;
    if (count === 0) return;
    const at = radios.findIndex((r) => r === document.activeElement);
    let next: number;
    if (e.key === "ArrowDown" || e.key === "ArrowRight") next = (at + 1) % count;
    else if (e.key === "ArrowUp" || e.key === "ArrowLeft") next = (at - 1 + count) % count;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = count - 1;
    else return;
    e.preventDefault();
    radios[next]?.focus();
  };

  return (
    <div
      ref={focusChecked}
      role="radiogroup"
      aria-labelledby={labelledBy}
      aria-busy={busy || undefined}
      className={`level-options${compact ? " compact" : ""}`}
      onKeyDown={onKey}
    >
      {PERMISSION_LEVELS.map((level) => {
        const copy = t.permissions.levels[level];
        const checked = value === level;
        const isDefault = level === DEFAULT_PERMISSION_LEVEL;
        const titleId = `${baseId}-${level}-title`;
        const bodyId = `${baseId}-${level}-body`;
        const tagId = `${baseId}-default`;
        return (
          <button
            key={level}
            type="button"
            role="radio"
            aria-checked={checked}
            aria-labelledby={titleId}
            aria-describedby={isDefault ? `${bodyId} ${tagId}` : bodyId}
            aria-disabled={disabled || undefined}
            tabIndex={level === tabStop ? 0 : -1}
            className={`choice-card level-option${checked ? " selected" : ""}${level === "full" ? " level-full" : ""}`}
            onClick={() => {
              if (disabled || checked) return;
              onSelect(level);
            }}
          >
            <span className="choice-dot" aria-hidden="true">
              {checked && <IconCheck size={12} />}
            </span>
            <span className="choice-text">
              <strong>
                <span id={titleId}>{copy.title}</span>
                {isDefault && (
                  <span id={tagId} className="tag">
                    {t.permissions.defaultTag}
                  </span>
                )}
              </strong>
              <span id={bodyId}>{copy.body}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}
