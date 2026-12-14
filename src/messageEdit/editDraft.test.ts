import { describe, expect, it } from "vitest";
import { MAX_TOTAL_BYTES, type PendingAttachment } from "../chat/attachments";
import type { ChatMessageRow, MessageAttachment } from "../types";
import {
  canEditRow,
  canSendDraft,
  editProblem,
  filesThatFit,
  isEditRefusal,
  rowsBefore,
  shownAsPending,
  startDraft,
  type EditDraft,
} from "./editDraft";

function row(id: number, role: string, content: string, extra: Partial<ChatMessageRow> = {}): ChatMessageRow {
  return {
    id,
    conversation_id: 7,
    role,
    content,
    model: null,
    created_at: "",
    partial: false,
    media_path: null,
    sources: [],
    ...extra,
  };
}

const PHOTO: MessageAttachment = { id: "a1", kind: "image", name: "foto.png", size: 10, path: "/p/a1.jpg", truncated: false };
const NOTES: MessageAttachment = { id: "d1", kind: "text", name: "notas.md", size: 5, path: null, truncated: false };

function added(id: string, status: PendingAttachment["status"] = "ready", size = 3): PendingAttachment {
  return { id, kind: "text", name: `${id}.md`, size, previewPath: null, status, text: "x" };
}

function draft(extra: Partial<EditDraft> = {}): EditDraft {
  return { ...startDraft(row(3, "user", "hola", { attachments: [PHOTO, NOTES] }), 7), ...extra };
}

describe("startDraft", () => {
  it("copies the message text and attachments", () => {
    const d = startDraft(row(3, "user", "hola", { attachments: [PHOTO] }), 7);
    expect(d).toEqual({
      messageId: 3,
      revision: 0,
      conversationId: 7,
      original: "hola",
      text: "hola",
      originalAttachments: [PHOTO],
      kept: [PHOTO],
      added: [],
    });
  });

  it("treats a row without attachments as having none", () => {
    expect(startDraft(row(3, "user", "hola"), 7).kept).toEqual([]);
  });
});

describe("canEditRow", () => {
  it("allows stored user messages only", () => {
    expect(canEditRow(row(3, "user", "hola"))).toBe(true);
    expect(canEditRow(row(4, "assistant", "hola"))).toBe(false);
    expect(canEditRow(row(5, "system", "hola"))).toBe(false);
    // The optimistic bubble of a send in flight has a negative id.
    expect(canEditRow(row(-17, "user", "hola"))).toBe(false);
  });
});

describe("canSendDraft", () => {
  it("is off while nothing changed", () => {
    expect(canSendDraft(draft())).toBe(false);
    expect(canSendDraft(draft({ text: "  hola \n" }))).toBe(false);
  });

  it("is off while the text is empty, whatever the attachments", () => {
    expect(canSendDraft(draft({ text: "   " }))).toBe(false);
    expect(canSendDraft(draft({ text: "", added: [added("n1")] }))).toBe(false);
  });

  it("is on when the text changed", () => {
    expect(canSendDraft(draft({ text: "hola, mundo" }))).toBe(true);
  });

  it("is on when an attachment was removed or added", () => {
    expect(canSendDraft(draft({ kept: [PHOTO] }))).toBe(true);
    expect(canSendDraft(draft({ added: [added("n1")] }))).toBe(true);
  });

  it("waits for an added document to be read", () => {
    expect(canSendDraft(draft({ added: [added("n1", "reading")] }))).toBe(false);
  });
});

describe("rows around the edited message", () => {
  const rows = [row(1, "user", "a"), row(2, "assistant", "b"), row(3, "user", "c"), row(4, "assistant", "d")];

  it("keeps only the rows before it", () => {
    expect(rowsBefore(rows, 3).map((r) => r.id)).toEqual([1, 2]);
    expect(rowsBefore(rows, 1)).toEqual([]);
    expect(rowsBefore(rows, 99)).toEqual(rows);
  });
});

describe("chips", () => {
  it("shows the kept attachments, then the added files", () => {
    const d = draft({ kept: [PHOTO, { ...NOTES, truncated: true }], added: [added("n1", "reading")] });
    expect(shownAsPending(d)).toEqual([
      { id: "a1", kind: "image", name: "foto.png", size: 10, previewPath: "/p/a1.jpg", status: "ready", truncated: false },
      { id: "d1", kind: "text", name: "notas.md", size: 5, previewPath: null, status: "ready", truncated: true },
      { id: "n1", kind: "text", name: "n1.md", size: 3, previewPath: null, status: "reading", text: "x" },
    ]);
  });
});

describe("filesThatFit", () => {
  it("stops at the composer's file count", () => {
    const nine = Array.from({ length: 9 }, () => ({ size: 1 }));
    // Two kept attachments leave room for eight more.
    expect(filesThatFit(draft(), nine)).toEqual({ fit: 8, reason: "too_many" });
    expect(filesThatFit(draft({ kept: [], added: [] }), nine)).toEqual({ fit: 9, reason: null });
  });

  it("stops at the composer's total size, counting kept and added files", () => {
    // Kept: 10 + 5 bytes; added: 3 bytes.
    const d = draft({ added: [added("n1")] });
    expect(filesThatFit(d, [{ size: MAX_TOTAL_BYTES - 18 }])).toEqual({ fit: 1, reason: null });
    expect(filesThatFit(d, [{ size: MAX_TOTAL_BYTES - 17 }])).toEqual({ fit: 0, reason: "total_too_large" });
    expect(filesThatFit(d, [{ size: 1 }, { size: MAX_TOTAL_BYTES }])).toEqual({ fit: 1, reason: "total_too_large" });
  });
});

describe("editProblem", () => {
  it("maps the core's refusals before the save", () => {
    expect(editProblem("attachments:too_many")).toEqual({ kind: "attach", reason: "too_many", name: "" });
    expect(editProblem("msgedit:busy")).toEqual({ kind: "busy" });
    expect(editProblem("msgedit:save")).toEqual({ kind: "save" });
    expect(editProblem("msgedit:not_found")).toEqual({ kind: "gone" });
    expect(editProblem("message is empty")).toEqual({ kind: "save" });
    expect(editProblem("skill:not_found")).toEqual({ kind: "skill" });
  });

  it("leaves any other failure unexplained", () => {
    expect(editProblem(new Error("boom"))).toBeNull();
    expect(editProblem("stream: could not start")).toBeNull();
  });

  it("tells which refusals the edit handles alone", () => {
    expect(isEditRefusal("msgedit:busy")).toBe(true);
    expect(isEditRefusal("attachments:too_large")).toBe(true);
    // The app's own skill recovery runs for a removed skill.
    expect(isEditRefusal("skill:not_found")).toBe(false);
    expect(isEditRefusal("stream: could not start")).toBe(false);
  });
});
