// @vitest-environment jsdom
// The chat models for the composer's slider: the served ids first, then
// ranked by the catalog's intelligence once it arrives.
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import type { ModelInfo } from "./types";
import { useChatModels } from "./useChatModels";

function info(id: string, intelligence: number | null): ModelInfo {
  return {
    id,
    display_name: null,
    mode: "chat",
    intelligence,
    vision: false,
    audio_input: null,
    function_calling: null,
    tool_choice: null,
    reasoning: null,
    response_schema: null,
    reasoning_effort_levels: null,
    context_window: null,
    max_output_tokens: null,
  };
}

function useHarness(initial: string) {
  const [model, setModel] = useState(initial);
  const models = useChatModels(setModel, "fallback");
  return { model, models };
}

afterEach(() => cleanup());

describe("useChatModels", () => {
  it("ranks the served models by the catalog's intelligence", async () => {
    resetTauri({
      models_list: () => ["deepseek-v4-flash", "glm5.3", "glm5.3-flash"],
      models_catalog: () => [info("deepseek-v4-flash", 2), info("glm5.3", 3), info("glm5.3-flash", 1)],
    });
    const { result } = renderHook(() => useHarness("deepseek-v4-flash"));
    await waitFor(() => expect(result.current.models).toEqual(["glm5.3-flash", "deepseek-v4-flash", "glm5.3"]));
    expect(result.current.model).toBe("deepseek-v4-flash");
  });

  it("keeps the served order when the catalog is unavailable", async () => {
    resetTauri({ models_list: () => ["b", "a"] });
    const { result } = renderHook(() => useHarness("a"));
    await waitFor(() => expect(result.current.models).toEqual(["b", "a"]));
    expect(result.current.model).toBe("a");
  });

  it("moves to the headliner when the selected model is not served", async () => {
    resetTauri({ models_list: () => ["b", "a"], models_catalog: () => [] });
    const { result } = renderHook(() => useHarness("gone"));
    await waitFor(() => expect(result.current.model).toBe("b"));
  });

  it("falls back to the given default when nothing is served", async () => {
    resetTauri({ models_list: () => [], models_catalog: () => [] });
    const { result } = renderHook(() => useHarness("gone"));
    await waitFor(() => expect(result.current.model).toBe("fallback"));
    expect(result.current.models).toEqual([]);
  });

  it("keeps the current model when the list cannot be loaded", async () => {
    resetTauri({});
    const { result } = renderHook(() => useHarness("kept"));
    await new Promise((resolve) => queueMicrotask(() => resolve(undefined)));
    expect(result.current.model).toBe("kept");
    expect(result.current.models).toEqual([]);
  });
});
