// @vitest-environment jsdom
// Contract test: command names and argument keys must match the Rust core
// exactly (src-tauri/src/lib.rs generate_handler!, camelCase args).
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import {
  addGrant,
  browsingHostOf,
  CLOSED_BROWSER,
  fetchWebPreview,
  getExtensionStatus,
  isDeclined,
  normalizeExtensionStatus,
  readFileForPreview,
  respondToApproval,
  setBrowserBackend,
} from "./core";
import { loadGrants, useWorkspace } from "./workspace";
import type { GrantView } from "./types";

const grant = (overrides: Partial<GrantView> = {}): GrantView => ({
  id: "g1",
  canonical_path: "/Users/ana/Proyecto",
  granted_at: "",
  profile_id: "nan",
  scope: "folder",
  ...overrides,
});

describe("core IPC contract", () => {
  beforeEach(() => resetTauri());

  it("answers approvals with approvalId", async () => {
    resetTauri({ tools_approval_respond: () => undefined });
    await respondToApproval("a-1", false);
    expect(invokedWith("tools_approval_respond")).toEqual([{ approvalId: "a-1", granted: false }]);
  });

  it("adds a folder with tools_grant_add and the profile only", async () => {
    resetTauri({ tools_grant_add: () => grant() });
    expect(await addGrant("nan")).toEqual(grant());
    expect(invokedWith("tools_grant_add")).toEqual([{ profileId: "nan" }]);
  });

  it("fetches web previews and decodes file previews", async () => {
    const page = { url: "https://example.com/", title: null, content_type: "text/markdown", text: "hi" };
    resetTauri({
      web_preview_fetch: () => page,
      preview_read_file: () => ({ base64: btoa("\u0000ÿAB"), size: 4 }),
    });
    expect(await fetchWebPreview("nan", "https://example.com/")).toEqual(page);
    expect(invokedWith("web_preview_fetch")).toEqual([{ profileId: "nan", url: "https://example.com/" }]);
    expect(Array.from(await readFileForPreview("nan", "/Users/ana/Proyecto/a.bin"))).toEqual([0, 255, 65, 66]);
    expect(invokedWith("preview_read_file")).toEqual([{ profileId: "nan", path: "/Users/ana/Proyecto/a.bin" }]);
  });

  it("sets the browser backend and reads the extension status (F5)", async () => {
    resetTauri({
      tools_set_browser_backend: (args) => args?.backend,
      extension_status: () => ({ state: "connected", ext_version: "0.1.0" }),
    });
    expect(await setBrowserBackend("extension")).toBe("extension");
    expect(invokedWith("tools_set_browser_backend")).toEqual([{ backend: "extension" }]);
    expect(await getExtensionStatus()).toEqual({ state: "connected", ext_version: "0.1.0" });
    expect(invokedWith("extension_status")).toEqual([undefined]);
  });

  it("reads an unknown or malformed extension status as not installed", () => {
    expect(normalizeExtensionStatus({ state: "disconnected" })).toEqual({ state: "disconnected" });
    expect(normalizeExtensionStatus({ state: "incompatible", ext_version: "9.0.0", update: "app" })).toEqual({
      state: "incompatible",
      ext_version: "9.0.0",
      update: "app",
    });
    // An unknown side to update means the extension (the safer advice).
    expect(normalizeExtensionStatus({ state: "incompatible", ext_version: 3, update: "x" })).toEqual({
      state: "incompatible",
      ext_version: "",
      update: "extension",
    });
    expect(normalizeExtensionStatus({ state: "connected" })).toEqual({ state: "connected", ext_version: "" });
    expect(normalizeExtensionStatus({ state: "debugging" })).toEqual({ state: "not_installed" });
    expect(normalizeExtensionStatus(null)).toEqual({ state: "not_installed" });
  });
});

describe("workspace", () => {
  it("loads the grants of the active profile only", async () => {
    resetTauri({
      tools_grant_list: () => [
        grant({ id: "cw", scope: "computer_wide", canonical_path: "/Users/ana" }),
        grant(),
        grant({ id: "x", profile_id: "helmcode" }),
      ],
    });
    expect((await loadGrants("nan")).map((g) => g.id)).toEqual(["cw", "g1"]);
  });

  it("splits the whole-computer grant from the folders", async () => {
    resetTauri({
      tools_grant_list: () => [grant({ id: "cw", scope: "computer_wide", canonical_path: "/Users/ana" }), grant()],
    });
    const { result } = renderHook(() => useWorkspace("nan"));
    await waitFor(() => expect(result.current.computerWide?.id).toBe("cw"));
    expect(result.current.folders.map((g) => g.id)).toEqual(["g1"]);
  });

  it("enables the whole computer with the profile only", async () => {
    resetTauri({
      tools_grant_list: () => [],
      tools_grant_computer_wide: () => grant({ id: "cw", scope: "computer_wide" }),
    });
    const { result } = renderHook(() => useWorkspace("nan"));
    await act(async () => {
      expect(await result.current.enableComputerWide()).toBe(true);
    });
    expect(invokedWith("tools_grant_computer_wide")).toEqual([{ profileId: "nan" }]);
  });

  it("adds and picks folders with the profile only", async () => {
    resetTauri({ tools_grant_list: () => [], tools_grant_add: () => grant({ id: "g2" }) });
    const { result } = renderHook(() => useWorkspace("nan"));
    await act(async () => {
      expect(await result.current.addFolder()).toBe(true);
      expect((await result.current.pickFolder())?.id).toBe("g2");
    });
    expect(invokedWith("tools_grant_add")).toEqual([{ profileId: "nan" }, { profileId: "nan" }]);
  });

  it("re-picks a folder: revokes the old grant only when the core returns another one", async () => {
    let next = grant({ id: "g2" });
    resetTauri({
      tools_grant_list: () => [grant()],
      tools_grant_add: () => next,
      tools_grant_revoke: () => undefined,
    });
    const { result } = renderHook(() => useWorkspace("nan"));
    await act(async () => {
      expect(await result.current.repickFolder("g1")).toBe(true);
    });
    expect(invokedWith("tools_grant_add")).toEqual([{ profileId: "nan" }]);
    expect(invokedWith("tools_grant_revoke")).toEqual([{ grantId: "g1" }]);
    next = grant();
    await act(async () => {
      await result.current.repickFolder("g1");
    });
    expect(invokedWith("tools_grant_revoke")).toEqual([{ grantId: "g1" }]);
  });
});

describe("browsingHostOf", () => {
  it("names the in-app page when the reply does not drive Chrome", () => {
    const view = { ...CLOSED_BROWSER, open: true, url: "https://old.example/a", agent_host: "ignored.example" };
    expect(browsingHostOf(view)).toBe("old.example");
  });

  it("ignores a stale in-app window while the reply drives Chrome", () => {
    const stale = { ...CLOSED_BROWSER, open: true, url: "https://old.example/a", in_chrome: true };
    expect(browsingHostOf({ ...stale, agent_host: "shop.example" })).toBe("shop.example");
    expect(browsingHostOf({ ...stale, agent_host: null })).toBeNull();
  });
});

describe("isDeclined", () => {
  it("recognises the core's declined native confirmation", () => {
    // tools_set_browser_backend rejects with the plain string "declined".
    expect(isDeclined("declined")).toBe(true);
    // Typed rejections ({kind, message}) carry it as the kind.
    expect(isDeclined({ kind: "declined", message: "no" })).toBe(true);
    expect(isDeclined(new Error("declined"))).toBe(true);
  });

  it("treats every other failure as a real failure", () => {
    expect(isDeclined("store_failed")).toBe(false);
    expect(isDeclined({ kind: "scope", message: "declined" })).toBe(false);
    expect(isDeclined(new Error("boom"))).toBe(false);
    expect(isDeclined(null)).toBe(false);
    expect(isDeclined(undefined)).toBe(false);
  });
});
