// @vitest-environment jsdom
// Settings > Working folders: folders and the whole computer have no
// approval mode of their own; the permission level decides when the
// assistant asks. Settings > Permissions comes first.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { I18nProvider } from "./i18n";
import { Settings } from "./Settings";
import { stubPermission } from "./test/permission";
import type { GrantView } from "./types";
import type { Workspace } from "./workspace";

afterEach(cleanup);
beforeEach(() =>
  resetTauri({
    tools_settings_get: () => ({ tools_allow_run_command: true }),
    memory_settings_get: () => ({ mode: "remote" }),
    app_info: () => ({ version: "0.2.11" }),
  }),
);

function grant(id: string, path: string, overrides: Partial<GrantView> = {}): GrantView {
  return { id, canonical_path: path, granted_at: "", profile_id: "nan", scope: "folder", ...overrides };
}

const WIDE = grant("cw", "/Users/ana", { scope: "computer_wide" });
const STRICT = grant("s", "/Users/ana/Contratos");
const OPEN = grant("o", "/Users/ana/Borradores");

function workspace(overrides: Partial<Workspace> = {}): Workspace {
  return {
    folders: [STRICT, OPEN],
    computerWide: WIDE,
    busy: false,
    error: "",
    clearError: vi.fn(),
    refresh: vi.fn(async () => {}),
    addFolder: vi.fn(async () => true),
    pickFolder: vi.fn(async () => null),
    repickFolder: vi.fn(async () => true),
    enableComputerWide: vi.fn(async () => true),
    disableComputerWide: vi.fn(async () => {}),
    removeGrant: vi.fn(async () => {}),
    ...overrides,
  };
}

function renderSettings(ws: Workspace, locale: "en" | "es" = "en") {
  return render(
    <I18nProvider initial={locale}>
      <Settings
        profile={{ id: "nan", name: "NaN", has_key: true, key_mask: null }}
        workspace={ws}
        permission={stubPermission()}
        voice="ef_dora"
        onVoiceChange={vi.fn()}
        onAskComputerWide={vi.fn()}
        onBack={vi.fn()}
        onSignOut={vi.fn()}
        signingOut={false}
        focusSection="folders"
      />
    </I18nProvider>,
  );
}

describe("working folders without approval modes", () => {
  it("shows no mode switch, no New folders selector and no still-asking warning", () => {
    renderSettings(workspace());
    expect(screen.queryByRole("radiogroup", { name: /Approval mode/ })).toBeNull();
    expect(screen.queryByRole("radiogroup", { name: "New folders" })).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("describes the whole computer through the permission level", () => {
    renderSettings(workspace());
    expect(
      screen.getByText(
        "The assistant can use any file in your user account. When it asks depends on your permission level.",
      ),
    ).toBeTruthy();
    cleanup();
    renderSettings(workspace(), "es");
    expect(
      screen.getByText(
        "El asistente puede usar cualquier archivo de tu usuario. Cuándo te pregunta depende de tu nivel de permisos.",
      ),
    ).toBeTruthy();
  });

  it("adds a folder with no mode", () => {
    const ws = workspace();
    renderSettings(ws);
    fireEvent.click(screen.getByRole("button", { name: /Add folder/ }));
    expect(ws.addFolder).toHaveBeenCalledWith();
  });

  it("renders Permissions before Working folders", () => {
    renderSettings(workspace());
    const perm = screen.getByRole("heading", { level: 1, name: "Permissions" });
    const folders = screen.getByRole("heading", { level: 1, name: "Working folders" });
    expect(perm.compareDocumentPosition(folders) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});
