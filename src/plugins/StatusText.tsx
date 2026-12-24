// The status of a plugin: a dot and its text.

import { usePluginStrings, type PluginStrings } from "./strings";
import type { PluginStatus } from "./types";

type Shown = PluginStatus | { kind: "unreadable" };

export function statusText({ status: s }: PluginStrings, status: Shown): string {
  return status.kind === "authorize" || status.kind === "failed" ? s[status.kind](status.names) : s[status.kind];
}

export function StatusText({ status }: { status: Shown }) {
  const p = usePluginStrings();
  return (
    <span className="plugin-status" data-status={status.kind}>
      <span className="plugin-status-dot" aria-hidden="true" />
      {statusText(p, status)}
    </span>
  );
}
