// Collects the core's "extension missing" events into chat cards.

import { useCallback, useEffect, useRef, useState } from "react";
import { onExtensionMissing } from "./api";
import { addMissing, dismissMissing, type MissingCard } from "./extensionMissing";

/// `anchorFor` gives where a new card of a conversation goes (see
/// [`MissingCard.anchorIndex`]); it is read when the event arrives.
export function useExtensionMissing(anchorFor: (conversationId: number) => number | null): {
  cards: MissingCard[];
  dismiss: (conversationId: number) => void;
} {
  const [cards, setCards] = useState<MissingCard[]>([]);
  const anchorRef = useRef(anchorFor);
  anchorRef.current = anchorFor;

  useEffect(() => {
    const unlisten = onExtensionMissing((missing) => {
      const anchor = anchorRef.current(missing.conversationId);
      setCards((prev) => addMissing(prev, missing, anchor));
    });
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, []);

  const dismiss = useCallback((conversationId: number): void => {
    setCards((prev) => dismissMissing(prev, conversationId));
  }, []);

  return { cards, dismiss };
}
