// A submenu of the composer's "+" menu and the items its flyouts are made
// of. The entry opens a flyout beside the menu on hover, click, Enter or
// Arrow Right; Arrow Up and Down move through the flyout's items, Arrow
// Left goes back to the entry, and a flyout opened by hover stays open
// during brief pointer exits. The content renders only while it is open, so
// a list inside it loads once the entry is expanded.

import { useRef, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { IconChevronDown } from "../icons";
import { useSubmenu } from "./useSubmenu";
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
  const { rootRef, shown, enter, leave, toggle, openKeyboard, close } = useSubmenu(disabled);
  const entryRef = useRef<HTMLButtonElement | null>(null);
  const back = (): void => {
    close();
    entryRef.current?.focus();
  };
  return (
    <div ref={rootRef} className="submenu" onMouseEnter={enter} onMouseLeave={leave}>
      <button
        ref={entryRef}
        type="button"
        role="menuitem"
        className={`composer-add-item${shown ? " active" : ""}`}
        aria-haspopup="menu"
        aria-expanded={shown !== null}
        disabled={disabled}
        onClick={toggle}
        onKeyDown={(e) => {
          if (e.key !== "ArrowRight") return;
          e.preventDefault();
          openKeyboard();
        }}
      >
        {icon}
        <span className="submenu-grow">{label}</span>
        <IconChevronDown size={14} className="submenu-chevron" />
      </button>
      {shown && (
        <div className="submenu-flyout-wrap">
          <div className="submenu-flyout" role="menu" aria-label={label} onKeyDown={flyoutKeys(back)}>
            {children(shown === "keyboard")}
          </div>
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
      <RowBody icon={icon} label={label} detail={detail} aside={aside} />
      <span className={`submenu-switch${on ? " on" : ""}`} aria-hidden="true" />
    </button>
  );
}

function RowBody({ icon, label, detail, aside }: Record<"icon" | "detail" | "aside", ReactNode> & { label: string }) {
  return (
    <>
      {icon}
      <span className="submenu-grow submenu-text">
        <span className="submenu-label">{label}</span>{" "}
        {detail && <span className="submenu-detail">{detail}</span>}
      </span>
      {aside && <span className="submenu-aside">{aside}</span>}
    </>
  );
}

/** A flyout row about one thing, that opens where to act on it. */
export function SubmenuLink({
  icon,
  label,
  detail,
  aside,
  name,
  autoFocus = false,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  /** A second, smaller line under the label. */
  detail: string;
  /** What it does, in short. */
  aside: string;
  /** What it does, in full: its accessible name. */
  name: string;
  autoFocus?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      className="composer-add-item submenu-switch-item"
      aria-label={name}
      autoFocus={autoFocus}
      onClick={onClick}
    >
      <RowBody icon={icon} label={label} detail={detail} aside={aside} />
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
