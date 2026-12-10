// The composer chip with the permission level. It opens a popover with the
// three levels; Escape, a click outside or moving focus out closes it.

import { useCallback, useId, useRef, useState } from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconChevronDown, IconShield } from "../icons";
import { useOutsideClose } from "../intelligence/useOutsideClose";
import type { PermissionLevel } from "./api";
import { LevelOptions } from "./LevelOptions";
import type { PermissionLevelState } from "./usePermissionLevel";
import "./permissions.css";

export function LevelChip({ permission }: { permission: PermissionLevelState }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [failed, setFailed] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const popId = useId();

  const close = useCallback(() => {
    setOpen(false);
    setFailed(false);
  }, []);
  useOutsideClose(open, rootRef, close);
  useEscape(open, (e) => {
    e.preventDefault();
    close();
    buttonRef.current?.focus();
  });

  if (permission.level === null) return null;
  const title = t.permissions.levels[permission.level].title;

  const pick = async (level: PermissionLevel): Promise<void> => {
    setFailed(false);
    if (await permission.choose(level)) {
      close();
      buttonRef.current?.focus();
    } else {
      setFailed(true);
    }
  };

  return (
    <div
      className="level-chip"
      ref={rootRef}
      onBlur={(e) => {
        const to = e.relatedTarget;
        if (open && to instanceof Node && !e.currentTarget.contains(to)) close();
      }}
    >
      <button
        ref={buttonRef}
        type="button"
        className={`level-chip-btn${permission.level === "full" ? " level-full" : ""}`}
        aria-label={`${t.permissions.chip}: ${title}`}
        title={t.permissions.chip}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? popId : undefined}
        aria-disabled={permission.busy || undefined}
        onClick={() => {
          if (permission.busy) return;
          if (open) close();
          else setOpen(true);
        }}
      >
        <IconShield size={14} />
        <span>{title}</span>
        <IconChevronDown size={12} />
      </button>
      {open && (
        <div id={popId} className="level-chip-pop" role="dialog" aria-label={t.permissions.chip}>
          <LevelOptions
            value={permission.level}
            disabled={permission.busy}
            onSelect={(level) => void pick(level)}
            label={t.permissions.chip}
            focusOnMount
            compact
          />
          {failed && (
            <p className="inline-error" role="alert">
              {t.permissions.failed}
            </p>
          )}
        </div>
      )}
    </div>
  );
}
