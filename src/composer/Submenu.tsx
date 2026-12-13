// A submenu of the composer's "+" menu and the items its flyouts are made
// of. The entry opens a flyout beside the menu on hover, click, Enter or
// Arrow Right; Arrow Up and Down move through the flyout's items, Arrow
// Left goes back to the entry, and a flyout opened by hover closes when the
// pointer leaves it. The flyout's content renders only while it is open, so
// a list inside it loads once the entry is expanded.

import { useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { IconChevronDown } from "../icons";
import "./submenu.css";

export function Submenu({
  icon,
  label,
  disabled = false,
  children,
}: {
  icon: ReactNode;
  label: string;
  disabled?: boolean;
  /** The flyout's items; `focusFirst` is true when the keyboard opened it. */
  children: (focusFirst: boolean) => ReactNode;
}) {
  // How the flyout is open: by pointer, or by keyboard, which moves focus into it.
  const [open, setOpen] = useState<"pointer" | "keyboard" | null>(null);
  const entryRef = useRef<HTMLButtonElement | null>(null);
  const shown = disabled ? null : open;
  const back = (): void => {
    setOpen(null);
    entryRef.current?.focus();
  };
  return (
    <div
      className="submenu"
      onMouseEnter={() => setOpen((current) => current ?? "pointer")}
      onMouseLeave={() => setOpen((current) => (current === "pointer" ? null : current))}
    >
      <button
        ref={entryRef}
        type="button"
        role="menuitem"
        className={`composer-add-item${shown ? " active" : ""}`}
        aria-haspopup="menu"
        aria-expanded={shown !== null}
        disabled={disabled}
        onClick={() => setOpen((current) => (current ? null : "pointer"))}
        onKeyDown={(e) => {
          if (e.key !== "ArrowRight") return;
          e.preventDefault();
          setOpen("keyboard");
        }}
      >
        {icon}
        <span className="submenu-grow">{label}</span>
        <IconChevronDown size={14} className="submenu-chevron" />
      </button>
      {shown && (
        <div className="submenu-flyout" role="menu" aria-label={label} onKeyDown={flyoutKeys(back)}>
          {children(shown === "keyboard")}
        </div>
      )}
    </div>
  );
}

/** Arrow Up and Down move through the flyout's items; Arrow Left goes back to its entry. */
function flyoutKeys(onBack: () => void) {
  return (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      e.stopPropagation();
      onBack();
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    e.stopPropagation();
    const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    const at = items.findIndex((b) => b === document.activeElement);
    items[(at + step + items.length) % items.length]?.focus();
  };
}

/** A flyout row with an on/off switch. A click runs `onClick`, which is
 *  usually a toggle; while `busy` it stays focusable and ignores clicks. */
export function SubmenuSwitch({
  icon,
  label,
  detail,
  aside,
  on,
  busy = false,
  disabled = false,
  autoFocus = false,
  onClick,
}: {
  icon?: ReactNode;
  label: string;
  /** A second, smaller line under the label. */
  detail?: ReactNode;
  /** A short tag before the switch. */
  aside?: ReactNode;
  on: boolean;
  busy?: boolean;
  disabled?: boolean;
  autoFocus?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      role="menuitemcheckbox"
      aria-checked={on}
      aria-busy={busy}
      className="composer-add-item submenu-switch-item"
      disabled={disabled}
      autoFocus={autoFocus}
      onClick={() => {
        if (!busy) onClick();
      }}
    >
      {icon}
      <span className="submenu-grow submenu-text">
        <span className="submenu-label">{label}</span>{" "}
        {detail && <span className="submenu-detail">{detail}</span>}
      </span>
      {aside && <span className="submenu-aside">{aside}</span>}
      <span className={`submenu-switch${on ? " on" : ""}`} aria-hidden="true" />
    </button>
  );
}

/** A flyout row that runs an action. */
export function SubmenuAction({
  icon,
  label,
  autoFocus = false,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  autoFocus?: boolean;
  onClick: () => void;
}) {
  return (
    <button type="button" role="menuitem" className="composer-add-item" autoFocus={autoFocus} onClick={onClick}>
      {icon}
      <span>{label}</span>
    </button>
  );
}

/** A line of text in the flyout (empty list, load failure, warning). */
export function SubmenuNote({ warning = false, children }: { warning?: boolean; children: ReactNode }) {
  return (
    <p className={`submenu-note${warning ? " warning" : ""}`} role={warning ? "note" : undefined}>
      {children}
    </p>
  );
}

export function SubmenuSeparator() {
  return <div className="submenu-sep" role="separator" />;
}
