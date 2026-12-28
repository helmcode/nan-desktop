// The composer's attachments: paperclip (native picker opened by the core),
// files dropped on the window (staged by the core from the native drop
// event), pasted images, and the chips' lifecycle (document text
// extraction, removal, hand-off to `chat_send`).
//
// Each draft keeps its own tray across chat switches and its first send.

import type { ClipboardEvent } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  discardAttachment,
  onAttachmentDrag,
  onAttachmentDropStarted,
  onAttachmentsDropped,
  pickAttachments,
  readAttachment,
  setAcceptingAttachments,
  setInternalAttachmentDrag,
  stageAttachmentBytes,
  type AttachmentInput,
  type StageResult,
} from "../core";
import type { MessageAttachment } from "../types";
import {
  EXTRACTION_TIMEOUT_MS,
  MAX_ATTACHMENTS,
  MAX_TOTAL_BYTES,
  attachmentPayload,
  clipboardImages,
  pendingAsMessageAttachments,
  stagedAsPending,
  extractDocument,
  withTimeout,
  fileToBase64,
  pastedName,
  type PendingAttachment,
} from "./attachments";

/// Why the last attach attempt failed (the core's reason, or `no_text` /
/// `read_failed` from the local extraction), for one file when known.
export interface AttachProblem {
  reason: string;
  name: string;
}

export interface ComposerAttachments {
  /// The chips of the conversation on screen.
  items: PendingAttachment[];
  firstFileName: (key: string) => string | undefined;
  problem: AttachProblem | null;
  /// A file is being dragged over the window.
  dragging: boolean;
  /// A document's text is still being read: sending waits.
  reading: boolean;
  pick: () => Promise<void>;
  paste: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  remove: (id: string) => void;
  /// The `chat_send` payload of the current chips.
  payload: () => AttachmentInput[];
  /// The chips as message attachments (optimistic bubble).
  asMessageAttachments: () => MessageAttachment[];
  /// Whether the current chips can go out (count and total size, the same
  /// caps the core enforces); flags the problem when not.
  validate: () => boolean;
  /// Clear after a send and return what was there, so a refused send can
  /// `restore` it.
  takeAll: () => PendingAttachment[];
  /// Take up to `max` ready IMAGE chips off the tray without discarding
  /// their files (the image edit mode uses them as references); documents
  /// stay.
  takeImages: (max: number) => PendingAttachment[];
  /// Put files back on the originating draft even after a chat switch.
  restore: (items: PendingAttachment[], reason: string | undefined, key: string) => void;
  /// Put files back (Edit on a queued message), capped at MAX_ATTACHMENTS:
  /// the extra ones are discarded with the "too many" notice.
  append: (items: readonly PendingAttachment[]) => void;
  /// Same, on an explicit draft (a deleted chat's queued files moving to a
  /// new unsaved chat). A document that arrives still `reading` (its
  /// previous reader dropped the result) is read here. Returns the files
  /// that did not fit (the caller puts them in another draft, in order); it
  /// never discards one.
  appendTo: (items: readonly PendingAttachment[], key: string) => PendingAttachment[];
  /// Discard every pending file of a conversation (it was deleted).
  discardFor: (draftKey: string) => void;
  dismissProblem: () => void;
}

type Trays = ReadonlyMap<string, PendingAttachment[]>;

export function useComposerAttachments({
  enabled,
  draftKey,
  pastedImageName,
  onAdded,
}: {
  /// The chat composer is on screen: drops elsewhere are discarded.
  enabled: boolean;
  /// The stable key of the draft on screen.
  draftKey: string;
  /// Base name of a pasted image without a file name.
  pastedImageName: string;
  /// Something was attached (the composer leaves image mode).
  onAdded?: () => void;
}): ComposerAttachments {
  const [trays, setTrays] = useState<Trays>(() => new Map());
  // The last notice and the conversation it is about: shown only there (a
  // late extraction notice from chat A never shows up in chat B).
  const [notice, setNotice] = useState<{ key: string; problem: AttachProblem } | null>(null);
  const [dragging, setDragging] = useState(false);
  const traysRef = useRef(trays);
  const keyRef = useRef(draftKey);
  keyRef.current = draftKey;
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;
  const onAddedRef = useRef(onAdded);
  onAddedRef.current = onAdded;
  const internalDragRef = useRef(false);

  const items = trays.get(draftKey) ?? [];
  const current = (): PendingAttachment[] => traysRef.current.get(keyRef.current) ?? [];
  const commit = (next: Trays): void => {
    traysRef.current = next;
    setTrays(next);
  };
  const withTray = (key: string, tray: PendingAttachment[]): Trays => {
    const next = new Map(traysRef.current);
    if (tray.length === 0) next.delete(key);
    else next.set(key, tray);
    return next;
  };
  /// Apply `fn` to the item with `id`, whatever conversation holds it.
  const updateEverywhere = (fn: (tray: PendingAttachment[]) => PendingAttachment[]): void => {
    const next = new Map<string, PendingAttachment[]>();
    for (const [key, tray] of traysRef.current) {
      const updated = fn(tray);
      if (updated.length > 0) next.set(key, updated);
    }
    commit(next);
  };

  /// Show `problem` on conversation `key` (default: the one on screen);
  /// `null` clears the notice.
  const setProblem = (problem: AttachProblem | null, key = keyRef.current): void => {
    setNotice(problem ? { key, problem } : null);
  };
  /// The conversation whose tray holds the item `id`.
  const keyOf = (id: string): string => {
    for (const [key, tray] of traysRef.current) if (tray.some((item) => item.id === id)) return key;
    return keyRef.current;
  };

  // Reads running now, by attachment id: a file is never read twice at once
  // (a chip appended while its read still runs waits for that one).
  const readingIdsRef = useRef<Set<string>>(new Set());
  const readDocument = useCallback(async (id: string, kind: PendingAttachment["kind"], name: string) => {
    try {
      const extracted = await withTimeout(
        readAttachment(id).then((bytes) => extractDocument(kind, bytes)),
        EXTRACTION_TIMEOUT_MS,
      );
      const key = keyOf(id);
      updateEverywhere((tray) => tray.map((item) => (item.id === id ? { ...item, status: "ready", ...extracted } : item)));
      if (extracted.text.trim().length === 0) setProblem({ reason: "no_text", name }, key);
    } catch {
      const key = keyOf(id);
      updateEverywhere((tray) => tray.filter((item) => item.id !== id));
      void discardAttachment(id).catch(() => {});
      setProblem({ reason: "read_failed", name }, key);
    }
  }, []);
  const startRead = useCallback(
    (item: PendingAttachment): void => {
      if (readingIdsRef.current.has(item.id)) return;
      readingIdsRef.current.add(item.id);
      void readDocument(item.id, item.kind, item.name).finally(() => readingIdsRef.current.delete(item.id));
    },
    [readDocument],
  );

  const add = useCallback(
    (result: StageResult, key: string) => {
      const tray = traysRef.current.get(key) ?? [];
      const room = MAX_ATTACHMENTS - tray.length;
      const accepted = result.staged.slice(0, Math.max(room, 0));
      const overflow = result.staged.slice(accepted.length);
      for (const extra of overflow) void discardAttachment(extra.id).catch(() => {});
      const first = result.rejected[0];
      if (overflow.length > 0) setProblem({ reason: "too_many", name: overflow[0].name }, key);
      else if (first) setProblem({ reason: first.reason, name: first.name }, key);
      else if (accepted.length > 0 && key === keyRef.current) setProblem(null);
      if (accepted.length === 0) return;
      const fresh = accepted.map(stagedAsPending);
      commit(withTray(key, [...tray, ...fresh]));
      if (key === keyRef.current) onAddedRef.current?.();
      for (const item of fresh) {
        if (item.status === "reading") startRead(item);
      }
    },
    [startRead],
  );

  // The core stages native drops only while the composer accepts them, and
  // never while a drag that started inside the page is running (WebKitGTK
  // can report an in-page drag of a file link as a file drop).
  useEffect(() => {
    void setAcceptingAttachments(enabled).catch(() => {});
  }, [enabled]);
  const setInternalDrag = useCallback((active: boolean) => {
    if (internalDragRef.current === active) return;
    internalDragRef.current = active;
    if (active) setDragging(false);
    void setInternalAttachmentDrag(active).catch(() => {});
  }, []);
  useEffect(() => {
    const start = () => setInternalDrag(true);
    const end = () => setInternalDrag(false);
    window.addEventListener("dragstart", start);
    window.addEventListener("dragend", end);
    window.addEventListener("drop", end);
    return () => {
      window.removeEventListener("dragstart", start);
      window.removeEventListener("dragend", end);
      window.removeEventListener("drop", end);
      void setAcceptingAttachments(false).catch(() => {});
    };
  }, [setInternalDrag]);

  // Match each staged result to the draft visible when the core accepted the drop.
  useEffect(() => {
    const dropDrafts = new Map<string, string>();
    const unlisten: Array<Promise<() => void>> = [
      onAttachmentDropStarted((id) => {
        if (enabledRef.current) dropDrafts.set(id, keyRef.current);
      }),
      onAttachmentsDropped((result) => {
        setDragging(false);
        const key = dropDrafts.get(result.drop_id);
        dropDrafts.delete(result.drop_id);
        if (key !== undefined) {
          add(result, key);
        } else {
          for (const staged of result.staged) void discardAttachment(staged.id).catch(() => {});
        }
      }),
      ...onAttachmentDrag(
        () => {
          if (enabledRef.current && !internalDragRef.current) setDragging(true);
        },
        () => {
          setDragging(false);
          setInternalDrag(false);
        },
      ),
    ];
    return () => {
      for (const promise of unlisten) void promise.then((fn) => fn()).catch(() => {});
    };
  }, [add, setInternalDrag]);

  const pick = useCallback(async () => {
    if (current().length >= MAX_ATTACHMENTS) {
      setProblem({ reason: "too_many", name: "" });
      return;
    }
    const key = keyRef.current;
    try {
      add(await pickAttachments(), key);
    } catch {
      setProblem({ reason: "protocol", name: "" }, key);
    }
  }, [add]);

  const paste = useCallback(
    (event: ClipboardEvent<HTMLTextAreaElement>) => {
      const files = clipboardImages(event.clipboardData);
      if (files.length === 0) return; // plain text paste: untouched
      event.preventDefault();
      const key = keyRef.current;
      void (async () => {
        const result: StageResult = { staged: [], rejected: [] };
        for (const file of files) {
          const name = pastedName(file, pastedImageName);
          try {
            result.staged.push(await stageAttachmentBytes(name, await fileToBase64(file)));
          } catch (err) {
            result.rejected.push({ name, reason: String(err) });
          }
        }
        add(result, key);
      })();
    },
    [add, pastedImageName],
  );

  const remove = useCallback((id: string) => {
    updateEverywhere((tray) => tray.filter((item) => item.id !== id));
    void discardAttachment(id).catch(() => {});
  }, []);

  const payload = useCallback((): AttachmentInput[] => attachmentPayload(current()), []);

  const asMessageAttachments = useCallback(
    (): MessageAttachment[] => pendingAsMessageAttachments(current()),
    [],
  );

  const validate = useCallback((): boolean => {
    const tray = current();
    if (tray.length > MAX_ATTACHMENTS) {
      setProblem({ reason: "too_many", name: "" });
      return false;
    }
    if (tray.reduce((sum, item) => sum + item.size, 0) > MAX_TOTAL_BYTES) {
      setProblem({ reason: "total_too_large", name: "" });
      return false;
    }
    return true;
  }, []);

  const appendTo = useCallback((more: readonly PendingAttachment[], key: string): PendingAttachment[] => {
    if (more.length === 0) return [];
    const tray = traysRef.current.get(key) ?? [];
    const room = Math.max(MAX_ATTACHMENTS - tray.length, 0);
    const kept = more.slice(0, room);
    if (kept.length > 0) {
      commit(withTray(key, [...tray, ...kept]));
      // A document whose reader is gone (its edit box ended) arrives with
      // its text missing: read it here, so the draft can be sent.
      for (const item of kept) if (item.status === "reading") startRead(item);
    }
    // Never discarded here: the caller moves the overflow to another draft,
    // in order, when it has one.
    return more.slice(room);
  }, [startRead]);

  const append = useCallback((more: readonly PendingAttachment[]) => {
    const extra = appendTo(more, keyRef.current);
    for (const file of extra) void discardAttachment(file.id).catch(() => {});
    if (extra.length > 0) setProblem({ reason: "too_many", name: extra[0].name });
  }, [appendTo]);

  const takeAll = useCallback((): PendingAttachment[] => {
    const taken = current();
    commit(withTray(keyRef.current, []));
    setProblem(null);
    return taken;
  }, []);

  const takeImages = useCallback((max: number): PendingAttachment[] => {
    if (max <= 0) return [];
    const tray = current();
    const taken = tray.filter((item) => item.kind === "image" && item.status === "ready" && item.previewPath).slice(0, max);
    if (taken.length === 0) return [];
    const ids = new Set(taken.map((item) => item.id));
    commit(withTray(keyRef.current, tray.filter((item) => !ids.has(item.id))));
    return taken;
  }, []);

  const restore = useCallback((previous: PendingAttachment[], reason: string | undefined, key: string) => {
    commit(withTray(key, [...(traysRef.current.get(key) ?? []), ...previous]));
    if (reason) setProblem({ reason, name: "" }, key);
  }, []);

  // The chat shell goes away (sign-out, account switch): every pending
  // file is discarded in the core.
  useEffect(
    () => () => {
      for (const tray of traysRef.current.values()) {
        for (const file of tray) void discardAttachment(file.id).catch(() => {});
      }
    },
    [],
  );

  const discardFor = useCallback((key: string) => {
    const tray = traysRef.current.get(key) ?? [];
    for (const file of tray) void discardAttachment(file.id).catch(() => {});
    if (tray.length > 0) commit(withTray(key, []));
  }, []);

  return {
    items,
    firstFileName: (key) => trays.get(key)?.[0]?.name,
    problem: notice && notice.key === draftKey ? notice.problem : null,
    dragging,
    reading: items.some((item) => item.status === "reading"),
    pick,
    paste,
    remove,
    payload,
    asMessageAttachments,
    validate,
    takeAll,
    takeImages,
    restore,
    append,
    appendTo,
    discardFor,
    dismissProblem: useCallback(() => setProblem(null), []),
  };
}
