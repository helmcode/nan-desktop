// Chat models ranked by intelligence for the composer's slider: the
// fastest on the left, the smartest on the right.

/** The known chat models, from fastest (left) to smartest (right). */
export const INTELLIGENCE_ORDER: readonly string[] = ["glm5.3-flash", "deepseek-v4-flash", "glm5.3"];

export type IntelligenceLevel = "low" | "medium" | "high" | "max";

/**
 * The offered models in slider order: the known ones by INTELLIGENCE_ORDER,
 * then any other model in the order the server listed it.
 */
export function rankModels(models: readonly string[]): string[] {
  const known = INTELLIGENCE_ORDER.filter((id) => models.includes(id));
  const unknown = models.filter((id) => !INTELLIGENCE_ORDER.includes(id));
  return [...known, ...unknown];
}

/** The level shown for each slider position, for `count` models. */
export function levelsFor(count: number): IntelligenceLevel[] {
  if (count <= 0) return [];
  if (count === 1) return ["medium"];
  if (count === 2) return ["low", "high"];
  if (count === 3) return ["low", "medium", "high"];
  return Array.from({ length: count }, (_, index): IntelligenceLevel => {
    if (index === 0) return "low";
    if (index === count - 1) return "max";
    return index / (count - 1) < 0.5 ? "medium" : "high";
  });
}
