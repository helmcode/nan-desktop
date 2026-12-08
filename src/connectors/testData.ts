// Fixtures shared by the connectors tests.

import type { ConnectorView, Snapshot } from "./types";

export function connector(patch: Partial<ConnectorView> = {}): ConnectorView {
  return {
    id: "c1",
    name: "Docs",
    url: "https://docs.example/mcp",
    origin: "mine",
    owner: true,
    auth: "bearer",
    header_names: [],
    oauth: {},
    enabled: true,
    permission_mode: "ask",
    status: { state: "connected" },
    tools: [
      {
        name: "search",
        title: "Search",
        description: "Search the docs",
        enabled: true,
      },
      { name: "fetch", title: null, description: null, enabled: false },
    ],
    ...patch,
  };
}

export function snapshot(patch: Partial<Snapshot> = {}): Snapshot {
  return {
    connectors: [connector()],
    default_mode: "ask",
    enabled_tools: 1,
    tool_warning_limit: 40,
    ...patch,
  };
}
