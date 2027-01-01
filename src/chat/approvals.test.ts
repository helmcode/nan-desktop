import { describe, expect, it } from "vitest";
import type { ApprovalRequest } from "../core";
import {
  approvalsReducer,
  cardFromRequest,
  isOpen,
  pendingConversationIds,
  placeCards,
  type ApprovalCardState,
} from "./approvals";

// The exact `tools://approval-request` payload the core serializes
// (src-tauri/src/tools/approvals.rs ApprovalRequest, snake_case).
const req = (approval_id: string, conversation_id: number | null = 1): ApprovalRequest => ({
  approval_id,
  conversation_id,
  action: "delete_path",
  title: "Borrar",
  text: "¿Borrar old.txt?",
  summary: "delete_path /Users/ana/Proyecto/old.txt (to trash)",
  path: "/Users/ana/Proyecto/old.txt",
  dest_path: null,
  command: null,
  diff_preview: null,
  permanent: false,
  expires_in_secs: 300,
});

describe("cardFromRequest (real core payload)", () => {
  it("carries the assistant's action_summary of a Chrome browser card (D23)", () => {
    const browser = { ...req("b"), action: "browser_payment", path: "shop.example" };
    const card = cardFromRequest({ ...browser, action_summary: "Pagar el pedido de 3 libros" }, 1);
    expect(card).toMatchObject({ target: "shop.example", actionSummary: "Pagar el pedido de 3 libros" });
    // The in-app browser and every file action send none.
    expect(cardFromRequest(browser, 1)).not.toHaveProperty("actionSummary");
    expect(cardFromRequest({ ...browser, action_summary: "   " }, 1)).not.toHaveProperty("actionSummary");
  });

  it("marks a card from the user's Chrome by the core's explicit flag, not by its summary", () => {
    const browser = { ...req("b"), action: "browser_login", path: "shop.example" };
    expect(cardFromRequest({ ...browser, in_chrome: true }, 1)).toMatchObject({ inChrome: true });
    expect(cardFromRequest({ ...browser, in_chrome: true, action_summary: "Entrar" }, 1)).toMatchObject({ inChrome: true });
    expect(cardFromRequest({ ...browser, action_summary: "Entrar" }, 1)).not.toHaveProperty("inChrome");
    expect(cardFromRequest({ ...browser, in_chrome: false }, 1)).not.toHaveProperty("inChrome");
  });

  it("carries a share_artifact request's details and names the file", () => {
    const share = {
      file_name: "website-calculadora.html",
      source: "website",
      location: "website-calculadora.html",
      title: "Calculadora",
      audience: "public",
      recipients: [],
      expires_days: 7,
      notify: false,
      risk: "public" as const,
    };
    const card = cardFromRequest(
      { ...req("s"), action: "share_artifact", path: "/tmp/nan/1/website-calculadora.html", share },
      3,
    );
    expect(card).toMatchObject({ id: "s", action: "share_artifact", target: "website-calculadora.html", share });
    expect(cardFromRequest(req("d"), 0)).not.toHaveProperty("share");
  });

  it("maps approval_id, path and the delete flags", () => {
    const card = cardFromRequest({ ...req("a"), permanent: true }, 2);
    expect(card).toMatchObject({
      id: "a",
      conversationId: 1,
      action: "delete_path",
      target: "/Users/ana/Proyecto/old.txt",
      destination: null,
      cwd: null,
      permanent: true,
      diffPreview: null,
      anchorIndex: 2,
    });
  });

  it("names the command line for run_command and shows its folder separately", () => {
    const card = cardFromRequest(
      { ...req("c"), action: "run_command", path: "/Users/ana/Proyecto", command: "ls -la" },
      null,
    );
    expect(card.target).toBe("ls -la");
    expect(card.cwd).toBe("/Users/ana/Proyecto");
  });

  it("keeps the diff preview of a write and falls back to the summary without a path", () => {
    const card = cardFromRequest(
      { ...req("w"), action: "write_file", path: null, diff_preview: "+hello", summary: "write_file x" },
      0,
    );
    expect(card.diffPreview).toBe("+hello");
    expect(card.target).toBe("write_file x");
  });

  it("keeps a null conversation as null", () => {
    expect(cardFromRequest(req("n", null), null).conversationId).toBeNull();
  });
});

function withCard(id = "a", anchor: number | null = 2): ApprovalCardState[] {
  return approvalsReducer([], { type: "request", request: req(id), anchorIndex: anchor });
}

describe("approvalsReducer (S14)", () => {
  it("adds a pending card anchored at the current message count", () => {
    const [card] = withCard();
    expect(card).toMatchObject({ id: "a", status: "pending", anchorIndex: 2, destination: null, failed: false });
    expect(isOpen(card)).toBe(true);
  });

  it("is idempotent for a repeated request id", () => {
    const state = withCard();
    expect(approvalsReducer(state, { type: "request", request: req("a"), anchorIndex: 9 })).toBe(state);
  });

  it("keeps the move destination", () => {
    const [card] = approvalsReducer([], {
      type: "request",
      request: { ...req("m"), action: "move_path", dest_path: "/Users/ana/Proyecto/new.txt" },
      anchorIndex: 0,
    });
    expect(card.destination).toBe("/Users/ana/Proyecto/new.txt");
  });

  it("collapses to an outcome when resolved", () => {
    let state = approvalsReducer(withCard(), { type: "sending", id: "a" });
    expect(state[0].status).toBe("sending");
    expect(isOpen(state[0])).toBe(true);
    state = approvalsReducer(state, { type: "resolved", id: "a", granted: false });
    expect(state[0].status).toBe("denied");
    expect(isOpen(state[0])).toBe(false);
  });

  it("accepts a core-side resolution while still pending (permission level or timeout)", () => {
    const state = approvalsReducer(withCard(), { type: "resolved", id: "a", granted: true });
    expect(state[0].status).toBe("granted");
  });

  it("returns to pending with an error flag when the answer fails to send", () => {
    let state = approvalsReducer(withCard(), { type: "sending", id: "a" });
    state = approvalsReducer(state, { type: "failed", id: "a" });
    expect(state[0]).toMatchObject({ status: "pending", failed: true });
  });

  it("ignores resolutions for unknown ids", () => {
    const state = withCard();
    expect(approvalsReducer(state, { type: "resolved", id: "zzz", granted: true })).toEqual(state);
  });

  it("clears a conversation", () => {
    expect(approvalsReducer(withCard(), { type: "clearConversation", conversationId: 1 })).toEqual([]);
  });
});

describe("placeCards", () => {
  it("places cards after their anchor and the rest at the tail", () => {
    let state = withCard("a", 1);
    state = approvalsReducer(state, { type: "request", request: req("b"), anchorIndex: 1 });
    state = approvalsReducer(state, { type: "request", request: req("c"), anchorIndex: null });
    state = approvalsReducer(state, { type: "request", request: req("d"), anchorIndex: 3 });
    state = approvalsReducer(state, { type: "request", request: req("x", 2), anchorIndex: 1 });
    const placed = placeCards(state, 1, 3);
    expect(placed.after.get(1)?.map((c) => c.id)).toEqual(["a", "b"]);
    expect(placed.tail.map((c) => c.id)).toEqual(["c", "d"]);
  });

  it("places nothing without an active conversation", () => {
    const placed = placeCards(withCard(), null, 5);
    expect(placed.after.size).toBe(0);
    expect(placed.tail).toEqual([]);
  });

  it("adds an in-app browser notice once, already resolved", () => {
    const notice = {
      type: "notice" as const,
      id: "site-used:4:example.com",
      conversationId: 4,
      action: "browser_site_used",
      target: "example.com",
      anchorIndex: 2,
    };
    const once = approvalsReducer([], notice);
    expect(once).toHaveLength(1);
    expect(once[0]).toMatchObject({ status: "granted", notice: true, conversationId: 4, target: "example.com" });
    expect(isOpen(once[0])).toBe(false);
    expect(approvalsReducer(once, notice)).toBe(once);
  });

  it("carries the browsing-protection reason from the core's request", () => {
    const base = {
      approval_id: "a",
      conversation_id: 1,
      action: "write_file",
      title: "",
      text: "",
      summary: "s",
      path: "/a",
      dest_path: null,
      command: null,
      diff_preview: null,
      permanent: false,
      expires_in_secs: 300,
    };
    expect(cardFromRequest({ ...base, after_browsing: true }, 0).afterBrowsing).toBe(true);
    expect(cardFromRequest(base, 0).afterBrowsing).toBeUndefined();
  });
});

describe("pendingConversationIds (sidebar dot)", () => {
  it("lists conversations with an open card, and drops answered, resolved and notice cards", () => {
    let cards: ApprovalCardState[] = [];
    cards = approvalsReducer(cards, { type: "request", request: req("a", 1), anchorIndex: 0 });
    cards = approvalsReducer(cards, { type: "request", request: req("b", 2), anchorIndex: null });
    cards = approvalsReducer(cards, { type: "request", request: req("c", null), anchorIndex: null });
    expect(pendingConversationIds(cards)).toEqual(new Set([1, 2]));
    cards = approvalsReducer(cards, { type: "sending", id: "b" });
    expect(pendingConversationIds(cards)).toEqual(new Set([1, 2]));
    cards = approvalsReducer(cards, { type: "resolved", id: "b", granted: false });
    cards = approvalsReducer(cards, {
      type: "notice",
      id: "site-used:3:example.com",
      conversationId: 3,
      action: "browser_site_used",
      target: "example.com",
      anchorIndex: null,
    });
    expect(pendingConversationIds(cards)).toEqual(new Set([1]));
  });
});

describe("Allow in this chat", () => {
  const sending = (card: ApprovalCardState): ApprovalCardState[] =>
    approvalsReducer([card], { type: "sending", id: card.id });

  it("carries the core's offer only when it is true", () => {
    expect(cardFromRequest({ ...req("a"), allow_in_chat: true }, 1).allowInChat).toBe(true);
    expect("allowInChat" in cardFromRequest({ ...req("b"), allow_in_chat: false }, 1)).toBe(false);
    expect("allowInChat" in cardFromRequest(req("c"), 1)).toBe(false);
  });

  it("not offered: back to pending, failed, without the offer", () => {
    const [card] = approvalsReducer(sending(cardFromRequest({ ...req("a"), allow_in_chat: true }, 1)), {
      type: "notOffered",
      id: "a",
    });
    expect(card?.status).toBe("pending");
    expect(card?.failed).toBe(true);
    expect(card?.chatNotOffered).toBe(true);
    expect(card && "allowInChat" in card).toBe(false);
  });

  it("not offered: the next answer drops the reason", () => {
    const [refused] = approvalsReducer(sending(cardFromRequest({ ...req("a"), allow_in_chat: true }, 1)), {
      type: "notOffered",
      id: "a",
    });
    const resent = refused ? sending(refused) : [];
    expect(resent[0]?.status).toBe("sending");
    expect(resent[0] && "chatNotOffered" in resent[0]).toBe(false);
    const [failed] = approvalsReducer(resent, { type: "failed", id: "a" });
    expect(failed?.failed).toBe(true);
    expect(failed && "chatNotOffered" in failed).toBe(false);
  });

  it("gone: a sending card is denied, as expired", () => {
    const [card] = approvalsReducer(sending(cardFromRequest(req("a"), 1)), { type: "gone", id: "a" });
    expect(card?.status).toBe("denied");
    expect(card?.failed).toBe(false);
    expect(card?.expired).toBe(true);
  });

  it("a plain denial carries no expiry", () => {
    const [card] = approvalsReducer(sending(cardFromRequest(req("a"), 1)), {
      type: "resolved",
      id: "a",
      granted: false,
    });
    expect(card?.status).toBe("denied");
    expect(card && "expired" in card).toBe(false);
  });

  it("not offered and gone leave a pending card alone", () => {
    const pending = [cardFromRequest({ ...req("a"), allow_in_chat: true }, 1)];
    expect(approvalsReducer(pending, { type: "notOffered", id: "a" })).toEqual(pending);
    expect(approvalsReducer(pending, { type: "gone", id: "a" })).toEqual(pending);
  });

  it("allowed in this chat survives the core's later resolved event", () => {
    let state = approvalsReducer(sending(cardFromRequest({ ...req("a"), allow_in_chat: true }, 1)), {
      type: "allowedInChat",
      id: "a",
    });
    expect(state[0]?.status).toBe("granted");
    expect(state[0]?.allowedInChat).toBe(true);
    state = approvalsReducer(state, { type: "resolved", id: "a", granted: true });
    expect(state[0]?.allowedInChat).toBe(true);
    state = approvalsReducer(state, { type: "resolved", id: "a", granted: false });
    expect(state[0]?.status).toBe("denied");
    expect(state[0] && "allowedInChat" in state[0]).toBe(false);
  });

  it("a late allowed in this chat leaves a card the core resolved as denied alone", () => {
    const denied = approvalsReducer(sending(cardFromRequest({ ...req("a"), allow_in_chat: true }, 1)), {
      type: "resolved",
      id: "a",
      granted: false,
    });
    expect(denied[0]?.status).toBe("denied");
    expect(approvalsReducer(denied, { type: "allowedInChat", id: "a" })).toEqual(denied);
    const pending = [cardFromRequest({ ...req("b"), allow_in_chat: true }, 1)];
    expect(approvalsReducer(pending, { type: "allowedInChat", id: "b" })).toEqual(pending);
  });

  it("allowed in this chat still labels a card the core reported as granted first", () => {
    let state = approvalsReducer(sending(cardFromRequest({ ...req("a"), allow_in_chat: true }, 1)), {
      type: "resolved",
      id: "a",
      granted: true,
    });
    state = approvalsReducer(state, { type: "allowedInChat", id: "a" });
    expect(state[0]?.status).toBe("granted");
    expect(state[0]?.allowedInChat).toBe(true);
  });
});

describe("a question from an MCP server", () => {
  const confirm = { kind: "form" as const, message: "Sure?", fields: [] };
  const asked = () =>
    approvalsReducer([], {
      type: "request",
      request: { ...req("q"), action: "connector_confirm", confirm },
      anchorIndex: 1,
    });

  it("reaches the card, and only that card", () => {
    expect(asked()[0]?.confirm).toEqual(confirm);
    expect(cardFromRequest(req("x"), 1)).not.toHaveProperty("confirm");
  });

  it("keeps the option picked whichever event closes the card first", () => {
    const sending = approvalsReducer(asked(), { type: "sending", id: "q" });
    const chosen = { type: "answered", id: "q", label: "Yes" } as const;
    const resolved = { type: "resolved", id: "q", granted: true } as const;
    for (const order of [[chosen, resolved], [resolved, chosen]]) {
      expect(order.reduce(approvalsReducer, sending)[0]).toMatchObject({ status: "granted", chosen: "Yes" });
    }
  });

  it("remembers that the user said no", () => {
    const sending = approvalsReducer(asked(), { type: "sending", id: "q" });
    const [card] = approvalsReducer(sending, { type: "answered", id: "q", declined: true });
    expect(card).toMatchObject({ status: "granted", declined: true });
    expect(card).not.toHaveProperty("chosen");
  });
});
