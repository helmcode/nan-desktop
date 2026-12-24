// The skill that a chat proposes: what it says, and the hint above its form.

import type { SkillDraft } from "./skills";

/** A draft for the form, plus why it opened from a chat, so the hint can say
 *  it. `fallback`: saving the chat asked the model but no summary arrived, and
 *  the start of the chat was copied instead. `proposed`: the model called
 *  save_chat_as_skill without the user asking for it. */
export type SkillFormDraft = SkillDraft & {
  origin?: "fallback" | "proposed";
};

/** The review hint above a form opened from a chat. */
export function reviewHintFor(
  s: { reviewHint: string; reviewHintDistilled: string; reviewHintFallback: string; reviewHintProposed: string },
  form: SkillFormDraft,
): string {
  if (form.origin === "proposed") return s.reviewHintProposed;
  if (form.origin === "fallback") return s.reviewHintFallback;
  return form.distilled ? s.reviewHintDistilled : s.reviewHint;
}
