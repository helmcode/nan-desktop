import { describe, expect, it } from "vitest";
import type { ModelInfo } from "../models/types";
import { fractionOf, levelsFor, nearestIndex, pointerFraction, rankModels } from "./intelligence";

const CATALOG: Pick<ModelInfo, "id" | "intelligence">[] = [
  { id: "deepseek-v4-flash", intelligence: 2 },
  { id: "glm5.3", intelligence: 3 },
  { id: "glm5.3-flash", intelligence: 1 },
];

describe("rankModels", () => {
  it("orders the models from fastest to smartest by the catalog's intelligence", () => {
    expect(rankModels(["deepseek-v4-flash", "glm5.3", "glm5.3-flash"], CATALOG)).toEqual([
      "glm5.3-flash",
      "deepseek-v4-flash",
      "glm5.3",
    ]);
  });

  it("keeps only the models the server offers", () => {
    expect(rankModels(["glm5.3", "deepseek-v4-flash"], CATALOG)).toEqual(["deepseek-v4-flash", "glm5.3"]);
  });

  it("puts models without a rank after the ranked ones, in their given order", () => {
    const catalog = [...CATALOG, { id: "alpha", intelligence: null }];
    expect(rankModels(["zeta", "glm5.3", "alpha", "glm5.3-flash"], catalog)).toEqual([
      "glm5.3-flash",
      "glm5.3",
      "zeta",
      "alpha",
    ]);
  });

  it("keeps the given order without a catalog", () => {
    expect(rankModels(["glm5.3", "glm5.3-flash"], [])).toEqual(["glm5.3", "glm5.3-flash"]);
  });

  it("does not change its input", () => {
    const list = ["glm5.3", "glm5.3-flash"];
    rankModels(list, CATALOG);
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

describe("slider geometry", () => {
  it("places each model evenly along the track, a lone one in the middle", () => {
    expect(fractionOf(0, 3)).toBe(0);
    expect(fractionOf(1, 3)).toBe(0.5);
    expect(fractionOf(2, 3)).toBe(1);
    expect(fractionOf(0, 1)).toBe(0.5);
  });

  it("reads the pointer as a fraction of the track, clamped to its ends", () => {
    expect(pointerFraction(150, 100, 200)).toBe(0.25);
    expect(pointerFraction(50, 100, 200)).toBe(0);
    expect(pointerFraction(400, 100, 200)).toBe(1);
    expect(pointerFraction(150, 100, 0)).toBe(0);
  });

  it("snaps a fraction to the nearest model", () => {
    expect(nearestIndex(0.2, 3)).toBe(0);
    expect(nearestIndex(0.3, 3)).toBe(1);
    expect(nearestIndex(0.74, 3)).toBe(1);
    expect(nearestIndex(0.76, 3)).toBe(2);
    expect(nearestIndex(0.9, 1)).toBe(0);
  });
});
