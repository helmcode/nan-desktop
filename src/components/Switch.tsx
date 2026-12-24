// The app's on/off switch (`.switch-row` markup) with `children` as its text.

import type { ReactNode } from "react";

export function Switch({
  label,
  checked,
  disabled = false,
  onChange,
  children,
}: {
  /** What assistive tech calls it. */
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
  children?: ReactNode;
}) {
  return (
    <label className="switch-row">
      <span className="switch">
        <input
          type="checkbox"
          role="switch"
          aria-label={label}
          checked={checked}
          disabled={disabled}
          onChange={(e) => onChange(e.currentTarget.checked)}
        />
        <span className="switch-track" aria-hidden="true" />
      </span>
      {children && <span className="switch-label">{children}</span>}
    </label>
  );
}
