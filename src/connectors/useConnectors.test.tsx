// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { emit, invokedWith, resetTauri } from "../test/tauriMock";
import { CONNECTORS_CHANGED_EVENT } from "./api";
import { snapshot } from "./testData";
import { useConnectors } from "./useConnectors";

afterEach(() => cleanup());

describe("useConnectors", () => {
  beforeEach(() => resetTauri());

  it("loads the snapshot and reloads it on the core's change event", async () => {
    let enabledTools = 1;
    resetTauri({
      connectors_list: () => snapshot({ enabled_tools: enabledTools }),
    });
    const { result } = renderHook(() => useConnectors());
    await waitFor(() => expect(result.current.snapshot?.enabled_tools).toBe(1));
    enabledTools = 7;
    act(() => emit(CONNECTORS_CHANGED_EVENT, null));
    await waitFor(() => expect(result.current.snapshot?.enabled_tools).toBe(7));
    expect(invokedWith("connectors_list")).toHaveLength(2);
  });

  it("drops a response that arrives after a newer one", async () => {
    let release: (value: unknown) => void = () => undefined;
    resetTauri({
      connectors_list: () => new Promise((resolve) => (release = resolve)),
      connectors_change: () => snapshot({ enabled_tools: 9 }),
    });
    const { result } = renderHook(() => useConnectors());
    await act(async () => {
      await result.current.change({ kind: "set_default_mode", mode: "allow" });
    });
    expect(result.current.snapshot?.enabled_tools).toBe(9);
    await act(async () => release(snapshot({ enabled_tools: 1 })));
    expect(result.current.snapshot?.enabled_tools).toBe(9);
  });

  it("sends a change as one argument and reports a failure", async () => {
    resetTauri({
      connectors_list: () => snapshot(),
      connectors_change: () => {
        throw new Error("Sign in to manage connectors.");
      },
    });
    const { result } = renderHook(() => useConnectors());
    await waitFor(() => expect(result.current.snapshot).not.toBeNull());
    let ok = true;
    await act(async () => {
      ok = await result.current.change({ kind: "delete", id: "c1" });
    });
    expect(ok).toBe(false);
    expect(result.current.failed).toBe(true);
    expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "delete", id: "c1" } }]);
  });

  it("does not report a change the user declined as a failure", async () => {
    resetTauri({
      connectors_list: () => snapshot(),
      connectors_change: () => Promise.reject("declined"),
    });
    const { result } = renderHook(() => useConnectors());
    await waitFor(() => expect(result.current.snapshot).not.toBeNull());
    let ok = true;
    await act(async () => {
      ok = await result.current.change({ kind: "set_mode", id: "c1", mode: "allow" });
    });
    expect(ok).toBe(false);
    expect(result.current.failed).toBe(false);
  });

  it("stops listening when unmounted", async () => {
    resetTauri({ connectors_list: () => snapshot() });
    const { unmount } = renderHook(() => useConnectors());
    await waitFor(() => expect(invokedWith("connectors_list")).toHaveLength(1));
    unmount();
    await act(async () => undefined);
    emit(CONNECTORS_CHANGED_EVENT, null);
    expect(invokedWith("connectors_list")).toHaveLength(1);
  });
});
