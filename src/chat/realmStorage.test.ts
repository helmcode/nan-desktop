import { beforeEach, describe, expect, it } from "vitest";
import { realmScopedKey } from "./realmStorage";
import { FOLDER_SELECTION_STORAGE_KEY, loadSelections, saveSelections } from "./folderSelection";

beforeEach(() => {
  window.localStorage.clear();
});

describe("realm-scoped renderer storage (privacy fix)", () => {
  it("scopes a key by the realm hash and keeps the bare key without one", () => {
    expect(realmScopedKey("k.v1", "0a1b")).toBe("k.v1:0a1b");
    expect(realmScopedKey("k.v1", "")).toBe("k.v1");
    expect(realmScopedKey("k.v1", "a")).not.toBe(realmScopedKey("k.v1", "b"));
  });

  it("keeps the folder selections per realm", () => {
    saveSelections({ "7": ["g1"] }, "realm-a");
    expect(loadSelections("realm-a")).toEqual({ "7": ["g1"] });
    // B's conversation 7 has no selection.
    expect(loadSelections("realm-b")).toEqual({});
    expect(window.localStorage.getItem(FOLDER_SELECTION_STORAGE_KEY)).toBeNull();
  });
});
