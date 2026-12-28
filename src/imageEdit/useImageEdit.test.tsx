// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { resetTauri } from "../test/tauriMock";
import { useImageEdit } from "./useImageEdit";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

afterEach(cleanup);

it("tells the images of the open edit as they are now, before the next render", async () => {
  resetTauri({
    image_edit_drop_target: () => undefined,
    image_edit_stage: () => ({ path: "/data/images/r.png", name: "r.png" }),
  });
  const { result } = renderHook(() =>
    useImageEdit({
      profileId: "nan",
      activeConversationId: 7,
      visible: true,
      ensureConversation: async () => 7,
      onJob: () => undefined,
      onDone: () => undefined,
      annotationSuffix: "",
    }),
  );
  expect(result.current.imagesOn(7)).toBeNull();
  await act(async () => result.current.startOn("/data/images/r.png", "fox", 2));

  // A deletion from another device can arrive between these two moments: an
  // image just added must not be missed (it would be lost with the edit).
  act(() => {
    const drawn = result.current;
    drawn.addImages([{ path: "/data/images/attachments/i1.jpg", label: "beach.jpg", messageId: null }]);
    expect(drawn.images).toHaveLength(1);
    expect(drawn.imagesOn(7)?.map((image) => image.label)).toEqual(["fox", "beach.jpg"]);
  });
  expect(result.current.imagesOn(8)).toBeNull();
});
