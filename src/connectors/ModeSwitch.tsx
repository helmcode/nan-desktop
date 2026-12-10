// "Ask every time" / "Allow without asking" radio pair of a connector and
// of new connectors. The allow option carries the warning tone; the core
// confirms it natively.

import { useI18n } from "../i18n";
import type { PermissionMode } from "./types";

export function ModeSwitch({
  label,
  value,
  onChange,
  disabled,
  showLabel = false,
}: {
  label: string;
  value: PermissionMode;
  onChange: (mode: PermissionMode) => void;
  disabled?: boolean;
  showLabel?: boolean;
}) {
  const { t } = useI18n();
  const options: Array<{ id: PermissionMode; text: string }> = [
    { id: "ask", text: t.connectors.modeAsk },
    { id: "allow", text: t.connectors.modeAllow },
  ];
  return (
    <div className="mode-switch-wrap">
      {showLabel && <span className="mode-switch-label">{label}</span>}
      <div className="mode-switch" role="radiogroup" aria-label={label}>
        {options.map((option) => (
          <button
            key={option.id}
            type="button"
            role="radio"
            aria-checked={value === option.id}
            className={`mode-option${value === option.id ? " selected" : ""}${option.id === "allow" ? " allow" : ""}`}
            onClick={() => value !== option.id && onChange(option.id)}
            disabled={disabled}
          >
            {option.text}
          </button>
        ))}
      </div>
    </div>
  );
}
