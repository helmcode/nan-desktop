import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ServerAnswer } from "./serverQuestion";
import { resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import type { ApprovalEvent } from "../chat/approvals";
import { answerAllowInChat, answerApproval, answerServer } from "./answerApproval";

beforeEach(() => resetTauri());

async function answer(result: () => unknown): Promise<ApprovalEvent[]> {
  resetTauri({ permissions_allow_in_chat: result });
  const events: ApprovalEvent[] = [];
  await answerAllowInChat("pa-1", (event) => events.push(event));
  return events;
}

const reject = (kind: string) => () => {
  throw { kind, message: kind };
};

describe("answerApproval", () => {
  async function respond(result: () => unknown, granted: boolean): Promise<ApprovalEvent[]> {
    resetTauri({ tools_approval_respond: result });
    const events: ApprovalEvent[] = [];
    await answerApproval("a-1", granted, (event) => events.push(event));
    return events;
  }

  it("resolves the card with the answer the core accepted", async () => {
    expect(await respond(() => undefined, false)).toEqual([
      { type: "sending", id: "a-1" },
      { type: "resolved", id: "a-1", granted: false },
    ]);
    expect(await respond(() => undefined, true)).toEqual([
      { type: "sending", id: "a-1" },
      { type: "resolved", id: "a-1", granted: true },
    ]);
  });

  it("reports a failed answer", async () => {
    expect((await respond(reject("io"), true))[1]).toEqual({ type: "failed", id: "a-1" });
  });
});

describe("answerAllowInChat", () => {
  it("marks the card allowed in this chat when the core accepts", async () => {
    expect(await answer(() => undefined)).toEqual([
      { type: "sending", id: "pa-1" },
      { type: "allowedInChat", id: "pa-1" },
    ]);
  });

  it("keeps the card answerable when the core does not offer it", async () => {
    expect((await answer(reject("not_offered")))[1]).toEqual({ type: "notOffered", id: "pa-1" });
  });

  it("closes the card when the request is stale or unknown", async () => {
    expect((await answer(reject("stale_approval")))[1]).toEqual({ type: "gone", id: "pa-1" });
    expect((await answer(reject("unknown_approval")))[1]).toEqual({ type: "gone", id: "pa-1" });
  });

  it("reports any other failure as a failed answer", async () => {
    expect((await answer(reject("io")))[1]).toEqual({ type: "failed", id: "pa-1" });
    expect((await answer(() => Promise.reject(new Error("boom"))))[1]).toEqual({ type: "failed", id: "pa-1" });
  });
});

describe("answerServer", () => {
  const accept = { action: "accept", content: { choice: "ONCE" } } as const;
  async function send(
    result: (args?: unknown) => unknown,
    answer: ServerAnswer = accept,
    label?: string,
  ): Promise<ApprovalEvent[]> {
    resetTauri({ tools_approval_answer: result });
    const events: ApprovalEvent[] = [];
    await answerServer("c-1", answer, label, (event) => events.push(event));
    return events;
  }

  it("sends the answer and keeps the label for the card", async () => {
    const sent = vi.fn();
    expect(await send(sent, accept, "Allow once")).toEqual([
      { type: "sending", id: "c-1" },
      { type: "answered", id: "c-1", label: "Allow once" },
    ]);
    expect(sent.mock.calls[0]?.[0]).toEqual({ approvalId: "c-1", answer: accept });
  });

  it("tells a no apart from an answer", async () => {
    expect((await send(vi.fn(), { action: "decline" }))[1]).toEqual({ type: "answered", id: "c-1", declined: true });
  });

  it("closes an expired question and lets any other failure be retried", async () => {
    expect((await send(reject("unknown_approval")))[1]).toEqual({ type: "gone", id: "c-1" });
    expect((await send(reject("io")))[1]).toEqual({ type: "failed", id: "c-1" });
  });
});
