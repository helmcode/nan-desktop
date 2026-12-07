// The chat card shown when the assistant's browser is the user's Chrome but
// the extension cannot act. One card per conversation, placed after the
// messages that were there when the first failure happened.

import type { ExtensionStatus } from "../core";

export type MissingStatus = Exclude<ExtensionStatus, { state: "connected" }>;

export interface ExtensionMissing {
  conversationId: number;
  status: MissingStatus;
}

export interface MissingCard extends ExtensionMissing {
  /// Messages before the card when it appeared; null: at the end.
  anchorIndex: number | null;
}

/// Record a failure: a conversation with a card keeps its place and shows
/// the latest state.
export function addMissing(
  cards: MissingCard[],
  missing: ExtensionMissing,
  anchorIndex: number | null,
): MissingCard[] {
  const current = cards.find((card) => card.conversationId === missing.conversationId);
  if (!current) return [...cards, { ...missing, anchorIndex }];
  return cards.map((card) => (card === current ? { ...card, status: missing.status } : card));
}

export function dismissMissing(cards: MissingCard[], conversationId: number): MissingCard[] {
  return cards.filter((card) => card.conversationId !== conversationId);
}

/// The cards of `conversationId` that go after message `slot` of `total`.
export function cardsAt(
  cards: MissingCard[],
  conversationId: number | null,
  slot: number,
  total: number,
): MissingCard[] {
  return cards.filter(
    (card) => card.conversationId === conversationId && Math.min(card.anchorIndex ?? total, total) === slot,
  );
}
