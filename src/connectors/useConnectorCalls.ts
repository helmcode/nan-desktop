// Collects the core's connector call and notice events into chat cards,
// loads the stored calls of the open conversation (again when one of its
// replies ends), ends the open cards of a reply that ended, and switches a
// connector to "Allow without asking" from its suggestion.

import { useCallback, useEffect, useReducer, useRef } from "react";
import {
  changeConnectors,
  connectorCallHistory,
  isDeclined,
  onChatEnded,
  onConnectorCall,
  onConnectorNotice,
} from "./api";
import type { NudgeScope } from "../chat/allowNudge";
import { callsReducer, INITIAL_CALLS, type CallsState, type ConnectorNudge } from "./callCards";

/** How an allow from the suggestion went: the user can decline the core's
 *  confirmation. */
export type AllowResult = "allowed" | "declined" | "failed";

export interface ConnectorCalls {
  state: CallsState;
  allow: (nudge: ConnectorNudge, scope: NudgeScope) => Promise<AllowResult>;
  dismissNudge: (nudge: ConnectorNudge) => void;
  dismissNotice: (conversationId: number) => void;
}

/// `anchorFor` gives where a new card of a conversation goes (messages
/// before it, or null for the end); it is read when the event arrives.
/// `conversationId` is the open conversation, whose stored calls are shown.
export function useConnectorCalls(
  anchorFor: (conversationId: number) => number | null,
  conversationId: number | null,
): ConnectorCalls {
  const [state, dispatch] = useReducer(callsReducer, INITIAL_CALLS);
  const anchorRef = useRef(anchorFor);
  anchorRef.current = anchorFor;

  const loadHistory = useCallback((id: number): void => {
    connectorCallHistory(id).then(
      (entries) => dispatch({ type: "history", conversationId: id, entries }),
      () => undefined,
    );
  }, []);

  useEffect(() => {
    if (conversationId !== null) loadHistory(conversationId);
  }, [conversationId, loadHistory]);

  useEffect(() => {
    const calls = onConnectorCall((event) =>
      dispatch({ type: "call", event, anchorIndex: anchorRef.current(event.conversationId) }),
    );
    const notices = onConnectorNotice((id) =>
      dispatch({ type: "notice", conversationId: id, anchorIndex: anchorRef.current(id) }),
    );
    const ended = onChatEnded((id) => {
      dispatch({ type: "ended", conversationId: id });
      loadHistory(id);
    });
    return () => {
      void calls.then((stop) => stop());
      void notices.then((stop) => stop());
      void ended.then((stop) => stop());
    };
  }, [loadHistory]);

  const allow = useCallback(async (nudge: ConnectorNudge, scope: NudgeScope): Promise<AllowResult> => {
    try {
      await changeConnectors(
        scope === "always"
          ? { kind: "set_mode", id: nudge.connectorId, mode: "allow" }
          : { kind: "allow_for_session", id: nudge.connectorId },
      );
    } catch (error) {
      return isDeclined(error) ? "declined" : "failed";
    }
    dispatch({ type: "allowed", conversationId: nudge.conversationId, connectorId: nudge.connectorId, scope });
    return "allowed";
  }, []);

  const dismissNudge = useCallback((nudge: ConnectorNudge): void => {
    dispatch({ type: "dismissNudge", conversationId: nudge.conversationId, connectorId: nudge.connectorId });
  }, []);

  const dismissNotice = useCallback((id: number): void => {
    dispatch({ type: "dismissNotice", conversationId: id });
  }, []);

  return { state, allow, dismissNudge, dismissNotice };
}
