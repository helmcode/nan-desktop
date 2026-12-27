// Display helpers shared by the notify modal and the history panel.

import type { Strings } from "../i18n";
import type { NotifyKind } from "./api";

export function kindLabel(t: Strings, kind: NotifyKind): string {
  return t.notify.kinds[kind] ?? kind;
}

/** "19 nov 2026" / "Nov 19, 2026"; empty for an unparsable date. */
export function formatNotifyDate(iso: string, locale: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleDateString(locale === "es" ? "es-ES" : "en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
}
