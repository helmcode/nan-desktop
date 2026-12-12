// Authorizing a connector in the browser from a card, a "+" menu row or
// step 2 of the dialog. Starting again replaces the authorization in
// progress; the core cancels the previous one.

import { useCallback, useRef, useState } from "react";
import { authorizeConnector, cancelAuthorization } from "./api";
import type { AuthorizeOutcome } from "./types";

export type AuthorizeState = { kind: "idle" } | { kind: "waiting" } | { kind: "finished"; outcome: AuthorizeOutcome };

export interface Authorize {
  state: AuthorizeState;
  /** Resolves with how the authorization ended. A failed call counts as `failed`. */
  start: (id: string) => Promise<AuthorizeOutcome>;
  cancel: () => void;
  /** Forget the last outcome. */
  reset: () => void;
}

export function useAuthorize(): Authorize {
  const [state, setState] = useState<AuthorizeState>({ kind: "idle" });
  const current = useRef<{ id: string; ticket: number } | null>(null);
  const tickets = useRef(0);

  const start = useCallback(async (id: string): Promise<AuthorizeOutcome> => {
    const ticket = ++tickets.current;
    current.current = { id, ticket };
    setState({ kind: "waiting" });
    let outcome: AuthorizeOutcome;
    try {
      outcome = await authorizeConnector(id);
    } catch {
      outcome = { result: "failed" };
    }
    if (current.current?.ticket === ticket) {
      current.current = null;
      setState({ kind: "finished", outcome });
    }
    return outcome;
  }, []);

  const cancel = useCallback(() => {
    const pending = current.current;
    if (pending) void cancelAuthorization(pending.id).catch(() => undefined);
  }, []);

  const reset = useCallback(() => setState({ kind: "idle" }), []);

  return { state, start, cancel, reset };
}

/** The message for a finished authorization whose outcome needs one: every outcome but `authorized`. */
export function authorizeMessage(
  state: AuthorizeState,
  copy: {
    cancelled: string;
    timedOut: string;
    rejected: string;
    refused: (error: string) => string;
    noRegistration: string;
    failed: string;
    limited: (seconds: number) => string;
  },
): string | null {
  if (state.kind !== "finished") return null;
  const { outcome } = state;
  switch (outcome.result) {
    case "authorized":
      return null;
    case "cancelled":
      return copy.cancelled;
    case "timed_out":
      return copy.timedOut;
    case "rejected":
      return copy.rejected;
    case "refused":
      return copy.refused(outcome.error);
    case "no_registration":
      return copy.noRegistration;
    case "failed":
      return copy.failed;
    case "limited":
      return copy.limited(outcome.retry_after_secs);
  }
}
