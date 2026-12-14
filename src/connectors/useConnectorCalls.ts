// Collects the core's connector call and notice events into chat cards,
// loads the stored calls of the open conversation (again when one of its
// replies ends) and ends the open cards of a reply that ended.

import { useCallback, useEffect, useReducer, useRef } from "react";
import { connectorCallHistory, onChatEnded, onConnectorCall, onConnectorNotice } from "./api";
import { callsReducer, INITIAL_CALLS, type CallsState } from "./callCards";

export interface ConnectorCalls {
  state: CallsState;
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

  const dismissNotice = useCallback((id: number): void => {
    dispatch({ type: "dismissNotice", conversationId: id });
  }, []);

  return { state, dismissNotice };
}
