// What the screens of the team share: their data, and their problems in words.

import type { Dispatch, SetStateAction } from "react";
import type { Strings } from "../i18n";
import { skillErrorText } from "./skills";
import { MAX_RECIPIENTS, MAX_SHARED_TITLE_CHARS, type Recipient, type ShareFailure, type TeamProblem, type TeamState } from "./team";

/** The team side of the view (Helmcode only; `null` hides all of it). */
export type TeamProps = {
  profileId: string;
  /** The org's `skills_sharing` flag: share is enabled only with it, shown
   *  disabled (with the reason) when it is off, and absent while unknown. */
  sharing: boolean | null;
  state: TeamState;
  onState: Dispatch<SetStateAction<TeamState>>;
  onRetry: () => void;
  /** The session-expired flow. */
  onSignIn: () => void;
};

/** A recipient as listed: the name, or the id when the server sent none. */
export function recipientLabel(recipient: Recipient): string {
  return recipient.name.trim() || recipient.user_id;
}

/** Localized text for a team problem. */
export function teamProblemText(t: Strings, problem: TeamProblem): string {
  const s = t.skills.team;
  switch (problem) {
    case "disabled":
      return s.disabled;
    case "expired":
      return s.expired;
    case "forbidden":
      return s.forbidden;
    case "rate_limited":
      return s.rateLimited;
    case "offline":
      return s.offline;
    case "invalid":
      return s.invalid;
    case "stale":
      return s.stale;
    case "name_taken":
      return s.nameTaken;
    case "library_full":
      return s.libraryFull;
    case "limit_reached":
      return s.limitReached;
    case "name_mismatch":
      return s.nameMismatch;
    case "recipient_not_member":
      return s.recipientNotMember;
    case "too_many_recipients":
      return s.peopleMax(MAX_RECIPIENTS);
    case "recipients_required":
      return s.recipientsRequired;
    case "recipient_is_author":
      return s.recipientIsAuthor;
    case "audience_invalid":
      return s.audienceInvalid;
    default:
      return s.generic;
  }
}

/**
 * What a failed share says. A validator refusal (the core's
 * or the server's, same codes) reads through `skillErrorText`, exactly like
 * a local save error; the share-only cases (title cap, offline, generic)
 * have their own copy, and anything the app cannot name keeps the raw
 * detail next to it so the next attempt shows the true reason. A secret is
 * the exception: the save text ("not saved") is false when sharing, so it
 * has share copy naming the file, or the skill (`title`) without a path.
 */
export function shareFailureText(
  t: Strings,
  failure: ShareFailure,
  title = "SKILL.md",
): { text: string; detail: string | null } {
  const s = t.skills.team;
  const { problem, reason, detail } = failure;
  if (problem === "invalid" && reason) {
    if (reason.code === "invalid_title" || reason.code === "title_too_long") {
      return { text: s.titleTooLong(MAX_SHARED_TITLE_CHARS), detail: null };
    }
    if (reason.code === "title_empty") return { text: s.titleEmpty, detail: null };
    if (reason.code === "secret_detected") {
      return { text: s.shareSecretDetected(reason.path ?? title), detail: null };
    }
    const text = skillErrorText(t, reason);
    if (text !== t.skills.errors.generic) return { text, detail: null };
    return { text: s.invalid, detail };
  }
  switch (problem) {
    case "invalid":
      return { text: s.invalid, detail };
    case "offline":
      return { text: s.shareOffline, detail: null };
    case "generic":
      return { text: s.shareFailed, detail };
    default:
      return { text: teamProblemText(t, problem), detail: null };
  }
}

export function formatDate(value: string, locale: string): string {
  if (!value) return "";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleDateString(locale);
}
