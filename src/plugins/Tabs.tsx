// A row of tabs and the panel of the picked one.

import { useId, type KeyboardEvent, type ReactNode } from "react";

export function Tabs<K extends string>({
  label,
  tabs,
  active,
  disabled = false,
  onPick,
  children,
}: {
  label: string;
  tabs: ReadonlyArray<{ key: K; text: string }>;
  active: K;
  disabled?: boolean;
  onPick: (key: K) => void;
  children: ReactNode;
}) {
  const id = useId();
  const onKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (step === 0 || disabled) return;
    e.preventDefault();
    const at = tabs.findIndex((tab) => tab.key === active);
    const next = (at + step + tabs.length) % tabs.length;
    onPick(tabs[next].key);
    e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]')[next]?.focus();
  };
  return (
    <>
      <div className="plugin-tabs" role="tablist" aria-label={label} onKeyDown={onKey}>
        {tabs.map((tab) => (
          <button
            key={tab.key}
            type="button"
            role="tab"
            id={`${id}-${tab.key}`}
            aria-selected={tab.key === active}
            aria-controls={`${id}-panel-${tab.key}`}
            tabIndex={tab.key === active ? 0 : -1}
            className="plugin-tab"
            disabled={disabled}
            onClick={() => onPick(tab.key)}
          >
            {tab.text}
          </button>
        ))}
      </div>
      {tabs.map(({ key }) => (
        <div
          key={key}
          className={key === active ? "plugin-tab-panel" : undefined}
          role="tabpanel"
          id={`${id}-panel-${key}`}
          aria-labelledby={`${id}-${key}`}
          hidden={key !== active}
        >
          {key === active && children}
        </div>
      ))}
    </>
  );
}
