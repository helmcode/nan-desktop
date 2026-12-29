// Fixtures shared by the connectors tests.

import type { ConnectorView } from "./types";

export function connector(patch: Partial<ConnectorView> = {}): ConnectorView {
  return {
    id: "c1",
    name: "Docs",
    url: "https://docs.example/mcp",
    origin: "mine",
    auth: "bearer",
    header_names: [],
    oauth: {},
    enabled: true,
    always_load: false,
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
