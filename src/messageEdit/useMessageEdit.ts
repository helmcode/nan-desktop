// The in-place edit of a sent message: the draft, the files added to it
// (picked through the core, documents read locally like the composer's)
// and the hand-off to the app's `send`, which replaces the message,
// removes every later message and starts the new reply.
//
// Each edit is a session with its own number. Cancel, a successful send,
// another conversation on screen and unmounting end the session; a picker,
// a document read or a send that finishes for an ended
// session changes nothing on screen.

import { useCallback, useEffect, useRef, useState } from "react";
import { discardAttachment, pickAttachments, readAttachment, type StageResult } from "../core";
import {
  EXTRACTION_TIMEOUT_MS,
  extractDocument,
  stagedAsPending,
  withTimeout,
  type PendingAttachment,
} from "../chat/attachments";
import type { ChatMessageRow, MessageAttachment } from "../types";
import { EDIT_NOT_FOUND, messageEditCheck } from "./api";
import {
  canSendDraft,
  editProblem,
  filesThatFit,
  startDraft,
  type EditDraft,
  type EditProblem,
} from "./editDraft";

/// What the app's `send` receives for an edit. `onError` gets the core's
/// error when the edit did not go out or its reply did not start.
export interface EditSubmit {
  messageId: number;
  revision: number;
  text: string;
  kept: MessageAttachment[];
  files: PendingAttachment[];
  onError: (err: unknown) => void;
}

export interface MessageEdit {
  draft: EditDraft | null;
  /// The draft whose message is not on screen (a refused edit before the
  /// reload, or a conversation another device rewrote); the app shows it
  /// after the messages.
  orphan: EditDraft | null;
  problem: EditProblem | null;
  sending: boolean;
  /// A reply or an image generation runs: Edit is hidden and Send is off.
  busy: boolean;
  /// Send is on: a changed draft, nothing running and the message still
  /// in the conversation.
  canSend: boolean;
  /// The message whose Edit button takes the focus back after a cancel.
  returnTo: number | null;
  /// The conversation was deleted on another device: the box's unsent text
  /// (only when it changed) and the files it added leave for the caller's
  /// unsent draft, and the session ends without discarding them. The stored
  /// message's own attachments are not unsent and are never copied. `null`
  /// when there is nothing to carry (an untouched box is not unsent text).
  takeForDeletion: (conversationId: number) => { text: string; files: PendingAttachment[] } | null;
  start: (row: ChatMessageRow) => void;
  setText: (text: string) => void;
  remove: (id: string) => void;
  pick: () => Promise<void>;
  cancel: () => void;
  submit: () => Promise<void>;
}

function discardFiles(files: readonly { id: string }[]): void {
  for (const file of files) void discardAttachment(file.id).catch(() => {});
}

/// State that callbacks also read synchronously, through a ref kept in step.
function useMirror<T>(initial: T): [T, { readonly current: T }, (next: T) => void] {
  const [value, setValue] = useState(initial);
  const ref = useRef(initial);
  const set = useCallback((next: T): void => {
    ref.current = next;
    setValue(next);
  }, []);
  return [value, ref, set];
}

export function useMessageEdit({
  conversationId,
  messages,
  busy,
  send,
}: {
  /// The conversation on screen.
  conversationId: number | null;
  messages: readonly ChatMessageRow[];
  busy: boolean;
  send: (request: EditSubmit) => Promise<boolean>;
}): MessageEdit {
  const [draft, draftRef, setDraft] = useMirror<EditDraft | null>(null);
  const [problem, problemRef, report] = useMirror<EditProblem | null>(null);
  const [sending, sendingRef, setSending] = useMirror(false);
  const [returnTo, setReturnTo] = useState<number | null>(null);
  const sessionRef = useRef(0);
  const sendRef = useRef(send);
  sendRef.current = send;
  const busyRef = useRef(busy);
  busyRef.current = busy;

  const update = useCallback(
    (change: (current: EditDraft) => EditDraft): void => {
      if (draftRef.current) setDraft(change(draftRef.current));
    },
    [draftRef, setDraft],
  );

  /// Ends the session. `discard`: its added files are not carried by a send.
  const finish = useCallback(
    (discard: boolean): void => {
      sessionRef.current += 1;
      if (discard) discardFiles(draftRef.current?.added ?? []);
      setReturnTo(null);
      setDraft(null);
      report(null);
    },
    [draftRef, setDraft, report],
  );

  // Another conversation on screen ends the edit, also while it is being
  // sent (the send keeps its files and its result is ignored).
  useEffect(() => {
    const current = draftRef.current;
    if (current && current.conversationId !== conversationId) finish(!sendingRef.current);
  }, [conversationId, draftRef, sendingRef, finish]);

  // Leaving the chat (sign-out, another realm) ends the edit.
  useEffect(
    () => () => {
      sessionRef.current += 1;
      if (!sendingRef.current) discardFiles(draftRef.current?.added ?? []);
    },
    [draftRef, sendingRef],
  );

  // The Edit button focuses itself on the render after a cancel only;
  // later remounts of the row (a reply ending, a conversation reopened)
  // leave the focus where it is.
  useEffect(() => {
    if (returnTo !== null) setReturnTo(null);
  }, [returnTo]);

  const sendable = useCallback(
    (current: EditDraft): boolean =>
      !sendingRef.current &&
      !busyRef.current &&
      problemRef.current?.kind !== "gone" &&
      canSendDraft(current),
    [sendingRef, problemRef],
  );

  const start = useCallback(
    (row: ChatMessageRow): void => {
      if (conversationId === null || sendingRef.current) return;
      finish(true);
      setDraft(startDraft(row, conversationId));
    },
    [conversationId, sendingRef, finish, setDraft],
  );

  const cancel = useCallback((): void => {
    const current = draftRef.current;
    if (!current || sendingRef.current) return;
    finish(true);
    setReturnTo(current.messageId);
  }, [draftRef, sendingRef, finish]);

  const setText = useCallback(
    (text: string): void => {
      if (problemRef.current && problemRef.current.kind !== "gone") report(null);
      update((current) => ({ ...current, text }));
    },
    [problemRef, report, update],
  );

  const remove = useCallback(
    (id: string): void => {
      const current = draftRef.current;
      if (!current || sendingRef.current) return;
      if (current.added.some((file) => file.id === id)) discardFiles([{ id }]);
      setDraft({
        ...current,
        kept: current.kept.filter((file) => file.id !== id),
        added: current.added.filter((file) => file.id !== id),
      });
    },
    [draftRef, sendingRef, setDraft],
  );

  const readDocument = useCallback(
    async (file: PendingAttachment, session: number): Promise<void> => {
      try {
        const extracted = await withTimeout(
          readAttachment(file.id).then((bytes) => extractDocument(file.kind, bytes)),
          EXTRACTION_TIMEOUT_MS,
        );
        if (sessionRef.current !== session) return;
        update((current) => ({
          ...current,
          added: current.added.map((item) => (item.id === file.id ? { ...item, status: "ready", ...extracted } : item)),
        }));
        if (extracted.text.trim().length === 0) report({ kind: "attach", reason: "no_text", name: file.name });
      } catch {
        if (sessionRef.current !== session) return;
        update((current) => ({ ...current, added: current.added.filter((item) => item.id !== file.id) }));
        discardFiles([file]);
        report({ kind: "attach", reason: "read_failed", name: file.name });
      }
    },
    [update, report],
  );

  const pick = useCallback(async (): Promise<void> => {
    const session = sessionRef.current;
    const opened = draftRef.current;
    if (!opened || sendingRef.current) return;
    if (filesThatFit(opened, [{ size: 0 }]).fit === 0) {
      report({ kind: "attach", reason: "too_many", name: "" });
      return;
    }
    let result: StageResult;
    try {
      result = await pickAttachments();
    } catch {
      if (sessionRef.current === session) report({ kind: "attach", reason: "protocol", name: "" });
      return;
    }
    const current = draftRef.current;
    if (sessionRef.current !== session || !current || sendingRef.current) {
      discardFiles(result.staged);
      return;
    }
    const { fit, reason } = filesThatFit(current, result.staged);
    const accepted = result.staged.slice(0, fit);
    const overflow = result.staged.slice(fit);
    discardFiles(overflow);
    const rejected = result.rejected[0];
    if (reason && overflow.length > 0) report({ kind: "attach", reason, name: overflow[0].name });
    else if (rejected) report({ kind: "attach", reason: rejected.reason, name: rejected.name });
    else if (accepted.length > 0) report(null);
    const fresh = accepted.map(stagedAsPending);
    if (fresh.length === 0) return;
    setDraft({ ...current, added: [...current.added, ...fresh] });
    for (const file of fresh) if (file.status === "reading") void readDocument(file, session);
  }, [draftRef, sendingRef, report, setDraft, readDocument]);

  const deliver = useCallback(
    async (current: EditDraft, session: number): Promise<void> => {
      setSending(true);
      report(null);
      const outcome: { error?: unknown } = {};
      const sent = await sendRef.current({
        messageId: current.messageId,
        revision: current.revision,
        text: current.text.trim(),
        kept: current.kept,
        files: current.added,
        onError: (err) => {
          outcome.error = err;
        },
      });
      if (sent) {
        setSending(false);
        if (sessionRef.current === session) finish(false);
        return;
      }
      // `send` declines without an error while a reply runs. An unexplained
      // failure may come after the save: the edit went out when its
      // original message is gone, and is unsure when that cannot be read.
      const refusal: EditProblem | null = outcome.error === undefined ? { kind: "busy" } : editProblem(outcome.error);
      const problem: EditProblem | null =
        refusal ??
        (await messageEditCheck(current.conversationId, current.messageId).then(
          (): EditProblem => ({ kind: "save" }),
          (err: unknown): EditProblem | null => (String(err) === EDIT_NOT_FOUND ? null : { kind: "unsure" }),
        ));
      // The box stays locked and hidden until the outcome is known.
      setSending(false);
      if (sessionRef.current !== session) {
        // The edit ended while it was sent: files of an edit that was not
        // saved are still staged and nobody holds them any more.
        if (problem && problem.kind !== "unsure") discardFiles(current.added);
        return;
      }
      if (problem) report(problem);
      else finish(false);
    },
    [setSending, report, finish],
  );

  const submit = useCallback(async (): Promise<void> => {
    const current = draftRef.current;
    if (!current || !sendable(current)) return;
    await deliver(current, sessionRef.current);
  }, [draftRef, sendable, deliver]);

  const orphan =
    draft && !sending && draft.conversationId === conversationId && !messages.some((m) => m.id === draft.messageId)
      ? draft
      : null;

  const takeForDeletion = useCallback(
    (id: number): { text: string; files: PendingAttachment[] } | null => {
      const current = draftRef.current;
      // A send in flight keeps its own outcome: its failure path already
      // takes the text and the files.
      if (!current || current.conversationId !== id || sendingRef.current) return null;
      sessionRef.current += 1;
      setReturnTo(null);
      setDraft(null);
      report(null);
      const text = current.text.trim() !== current.original.trim() ? current.text : "";
      // Only the files this box added are unsent: the stored message's own
      // attachments stay with it, never copied into a draft.
      if (text.trim().length === 0 && current.added.length === 0) {
        discardFiles(current.added);
        return null;
      }
      return { text, files: current.added };
    },
    [draftRef, sendingRef, setDraft, report],
  );

  return {
    draft,
    orphan,
    problem,
    sending,
    busy,
    returnTo,
    canSend: draft !== null && sendable(draft),
    takeForDeletion,
    start,
    setText,
    remove,
    pick,
    cancel,
    submit,
  };
}
