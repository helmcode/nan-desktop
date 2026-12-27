// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { readSidebarPrefs, SIDEBAR_STORAGE_KEY, writeSidebarPrefs } from "./sidebarPrefs";

afterEach(() => window.localStorage.clear());

describe("sidebar preferences", () => {
  it("starts expanded with the recents open", () => {
    expect(readSidebarPrefs()).toEqual({ collapsed: false, recentsOpen: true });
  });

  it("round-trips through storage", () => {
    writeSidebarPrefs({ collapsed: true, recentsOpen: false });
    expect(readSidebarPrefs()).toEqual({ collapsed: true, recentsOpen: false });
  });

  it("ignores a corrupted value field by field", () => {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, "{not json");
    expect(readSidebarPrefs()).toEqual({ collapsed: false, recentsOpen: true });
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, JSON.stringify({ collapsed: "yes", recentsOpen: false }));
    expect(readSidebarPrefs()).toEqual({ collapsed: false, recentsOpen: false });
  });

  it("falls back to the defaults when storage throws", () => {
    const broken = {
      getItem: () => {
        throw new Error("denied");
      },
    };
    expect(readSidebarPrefs(broken)).toEqual({ collapsed: false, recentsOpen: true });
  });
});
