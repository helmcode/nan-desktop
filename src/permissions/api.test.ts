import { beforeEach, describe, expect, it, vi } from "vitest";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { allowInChat, getPermissionLevel, normalizePermissionLevel, setPermissionLevel } from "./api";

beforeEach(() => resetTauri());

describe("permission level IPC", () => {
  it("reads the level with permissions_get_level", async () => {
    resetTauri({ permissions_get_level: () => "full" });
    expect(await getPermissionLevel()).toBe("full");
    expect(invokedWith("permissions_get_level")).toHaveLength(1);
  });

  it("reads an unknown level as Ask, the strictest, like the core", async () => {
    expect(normalizePermissionLevel("bogus")).toBe("ask");
    expect(normalizePermissionLevel(null)).toBe("ask");
    expect(normalizePermissionLevel("automatic")).toBe("automatic");
    resetTauri({ permissions_get_level: () => "allow" });
    expect(await getPermissionLevel()).toBe("ask");
  });

  it("sends the level and trusts the one the core kept (cancelled Full access)", async () => {
    resetTauri({ permissions_set_level: () => "automatic" });
    expect(await setPermissionLevel("full")).toBe("automatic");
    expect(invokedWith("permissions_set_level")).toEqual([{ level: "full" }]);
  });

  it("answers Allow in this chat with approvalId and passes typed rejections through", async () => {
    resetTauri({ permissions_allow_in_chat: () => undefined });
    await allowInChat("pa-1");
    expect(invokedWith("permissions_allow_in_chat")).toEqual([{ approvalId: "pa-1" }]);
    resetTauri({
      permissions_allow_in_chat: () => {
        throw { kind: "not_offered", message: "no" };
      },
    });
    await expect(allowInChat("pa-2")).rejects.toEqual({ kind: "not_offered", message: "no" });
  });
});
