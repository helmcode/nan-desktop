import { describe, expect, it } from "vitest";
import { INTELLIGENCE_ORDER, levelsFor, rankModels } from "./intelligence";

describe("rankModels", () => {
  it("orders the known models from fastest to smartest", () => {
    expect(INTELLIGENCE_ORDER).toEqual(["glm5.3-flash", "deepseek-v4-flash", "glm5.3"]);
    expect(rankModels(["deepseek-v4-flash", "glm5.3", "glm5.3-flash"])).toEqual([
      "glm5.3-flash",
      "deepseek-v4-flash",
      "glm5.3",
    ]);
  });

  it("keeps only the models the server offers", () => {
    expect(rankModels(["glm5.3", "deepseek-v4-flash"])).toEqual(["deepseek-v4-flash", "glm5.3"]);
  });

  it("puts models it does not know after the ranked ones, in their given order", () => {
    expect(rankModels(["zeta", "glm5.3", "alpha", "glm5.3-flash"])).toEqual(["glm5.3-flash", "glm5.3", "zeta", "alpha"]);
  });

  it("does not change its input", () => {
    const list = ["glm5.3", "glm5.3-flash"];
    rankModels(list);
    expect(list).toEqual(["glm5.3", "glm5.3-flash"]);
  });
});

describe("levelsFor", () => {
  it("names one level per position on the slider", () => {
    expect(levelsFor(0)).toEqual([]);
    expect(levelsFor(1)).toEqual(["medium"]);
    expect(levelsFor(2)).toEqual(["low", "high"]);
    expect(levelsFor(3)).toEqual(["low", "medium", "high"]);
    expect(levelsFor(4)).toEqual(["low", "medium", "high", "max"]);
    expect(levelsFor(5)).toEqual(["low", "medium", "high", "high", "max"]);
  });
});
