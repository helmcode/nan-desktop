import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CONNECTORS_CHANGED_EVENT } from "../connectors/api";
import { emit } from "../test/tauriMock";
import { PLUGINS_CHANGED_EVENT } from "./api";
import { useFresh } from "./useFresh";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

afterEach(cleanup);

const EVENTS = [PLUGINS_CHANGED_EVENT, CONNECTORS_CHANGED_EVENT];

describe("useFresh", () => {
  it("drops a read that ends after a newer one", async () => {
    const ends: Array<(value: string) => void> = [];
    const read = () => new Promise<string>((resolve) => ends.push(resolve));
    const { result } = renderHook(() => useFresh(read));
    await waitFor(() => expect(ends).toHaveLength(1));
    void result.current.refresh();
    expect(ends).toHaveLength(2);
    await act(async () => ends[1]("new"));
    await act(async () => ends[0]("old"));
    expect(result.current.value).toBe("new");
  });

  it.each(EVENTS)("reads again on %s, until it unmounts", async (event) => {
    let reads = 0;
    const read = async () => ++reads;
    const { result, unmount } = renderHook(() => useFresh(read));
    await waitFor(() => expect(result.current.value).toBe(1));
    await act(async () => emit(event, null));
    await waitFor(() => expect(result.current.value).toBe(2));
    await act(async () => unmount());
    await act(async () => emit(event, null));
    expect(reads).toBe(2);
  });
});
