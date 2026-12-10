// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { usePermissionLevel } from "./usePermissionLevel";

beforeEach(() => resetTauri());

describe("usePermissionLevel", () => {
  it("loads the stored level", async () => {
    resetTauri({ permissions_get_level: () => "ask" });
    const { result } = renderHook(() => usePermissionLevel());
    expect(result.current.level).toBeNull();
    await waitFor(() => expect(result.current.level).toBe("ask"));
    expect(result.current.loadFailed).toBe(false);
  });

  it("keeps the level the core returns when Full access is cancelled", async () => {
    resetTauri({ permissions_get_level: () => "automatic", permissions_set_level: () => "automatic" });
    const { result } = renderHook(() => usePermissionLevel());
    await waitFor(() => expect(result.current.level).toBe("automatic"));
    let ok = false;
    await act(async () => {
      ok = await result.current.choose("full");
    });
    expect(ok).toBe(true);
    expect(invokedWith("permissions_set_level")).toEqual([{ level: "full" }]);
    expect(result.current.level).toBe("automatic");
    expect(result.current.busy).toBe(false);
    expect(result.current.failed).toBe(false);
  });

  it("flags a failed change and resolves false", async () => {
    resetTauri({
      permissions_get_level: () => "automatic",
      permissions_set_level: () => {
        throw { kind: "io", message: "disk" };
      },
    });
    const { result } = renderHook(() => usePermissionLevel());
    await waitFor(() => expect(result.current.level).toBe("automatic"));
    let ok = true;
    await act(async () => {
      ok = await result.current.choose("ask");
    });
    expect(ok).toBe(false);
    expect(result.current.failed).toBe(true);
    expect(result.current.level).toBe("automatic");
    act(() => result.current.clearFailed());
    expect(result.current.failed).toBe(false);
  });

  it("surfaces a failed load and reads the level again on reload", async () => {
    let fail = true;
    resetTauri({
      permissions_get_level: () => {
        if (fail) throw { kind: "io", message: "disk" };
        return "full";
      },
    });
    const { result } = renderHook(() => usePermissionLevel());
    await waitFor(() => expect(result.current.loadFailed).toBe(true));
    expect(result.current.level).toBeNull();
    fail = false;
    act(() => result.current.reload());
    await waitFor(() => expect(result.current.level).toBe("full"));
    expect(result.current.loadFailed).toBe(false);
    expect(invokedWith("permissions_get_level").length).toBeGreaterThanOrEqual(2);
  });

  it("makes no call for the level already set", async () => {
    resetTauri({ permissions_get_level: () => "automatic", permissions_set_level: () => "automatic" });
    const { result } = renderHook(() => usePermissionLevel());
    await waitFor(() => expect(result.current.level).toBe("automatic"));
    await act(async () => {
      await result.current.choose("automatic");
    });
    expect(invokedWith("permissions_set_level")).toEqual([]);
  });

  it("sends one change at a time", async () => {
    let settle: (level: string) => void = () => {};
    resetTauri({
      permissions_get_level: () => "automatic",
      permissions_set_level: () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    });
    const { result } = renderHook(() => usePermissionLevel());
    await waitFor(() => expect(result.current.level).toBe("automatic"));
    let first: Promise<boolean> = Promise.resolve(false);
    let second: Promise<boolean> = Promise.resolve(false);
    act(() => {
      first = result.current.choose("full");
      second = result.current.choose("ask");
    });
    expect(invokedWith("permissions_set_level")).toEqual([{ level: "full" }]);
    await act(async () => {
      settle("full");
      await first;
      await second;
    });
    expect(result.current.level).toBe("full");
    expect(invokedWith("permissions_set_level")).toEqual([{ level: "full" }]);
  });
});
