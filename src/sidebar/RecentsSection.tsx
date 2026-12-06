// "Recents": the foldable heading the chat list sits under.

import type { ReactNode } from "react";
import { useI18n } from "../i18n";
import { IconChevronDown } from "../icons";

export function RecentsSection({
  open,
  onToggle,
  children,
}: {
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  const { t } = useI18n();
  return (
    <>
      <button
        type="button"
        className={`sidebar-section-heading${open ? "" : " folded"}`}
        aria-expanded={open}
        onClick={onToggle}
      >
        {t.sidebar.recents}
        <IconChevronDown size={13} />
      </button>
      {open && children}
    </>
  );
}
