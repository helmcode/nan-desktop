import { describe, expect, it } from "vitest";
import { isTeamConnected, withTeamConnected } from "./connected";
import { EMPTY_VIEW } from "./team";

describe("the team connected switch", () => {
  it("reads every team skill as connected until the user turns it off", () => {
    expect(isTeamConnected(EMPTY_VIEW, "sk_a")).toBe(true);
    expect(isTeamConnected({ ...EMPTY_VIEW, disconnected: ["sk_a"] }, "sk_a")).toBe(false);
  });

  it("turns one skill off and on again without touching the others", () => {
    const off = withTeamConnected({ ...EMPTY_VIEW, disconnected: ["sk_b"] }, "sk_a", false);
    expect(off.disconnected).toEqual(["sk_a", "sk_b"]);
    expect(withTeamConnected(off, "sk_a", false).disconnected).toEqual(["sk_a", "sk_b"]);
    expect(withTeamConnected(off, "sk_a", true).disconnected).toEqual(["sk_b"]);
  });
});
