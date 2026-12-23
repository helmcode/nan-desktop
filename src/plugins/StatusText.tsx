// The status of a plugin: a dot and its text.

import { usePluginStrings } from "./strings";
import type { PluginStatus } from "./types";

export function StatusText({ status }: { status: PluginStatus | { kind: "unreadable" } }) {
  const s = usePluginStrings().status;
  const text = status.kind === "authorize" || status.kind === "failed" ? s[status.kind](status.names) : s[status.kind];
  return (
    <span className="plugin-status" data-status={status.kind}>
      <span className="plugin-status-dot" aria-hidden="true" />
      {text}
    </span>
  );
}
