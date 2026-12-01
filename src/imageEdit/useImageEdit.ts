// The chat's image edit mode: which images the edit takes (base first, then
// references), the region marks, and the edit job. The instruction is typed
// in the chat composer; `submit` runs the existing edit core:
//
// - `image_edit_stage` makes an image the chat shows ready to edit (the
//   app's own images as they are; a user file from a working folder as a
//   staged copy, through the folder grants);
// - `image_edit_pick` opens the NATIVE multi-select dialog in the core and
//   stages only the chosen files (any folder, no grant needed);
// - files dropped on the chat window while editing arrive staged by the core
//   as `image_edit://dropped` (the paths come from the native drop event);
// - `image_edit_stage_annotation` stores the marked copy (base + magenta
//   marks) and `edit_images` runs the edit and persists the result as a chat
//   message, so it shows in this conversation like any other image.
//
// After a successful edit the result becomes the base for the next
// iteration; Esc or "Stop editing" leaves the mode.

import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ChatMessageRow } from "../types";
import {
  INITIAL_TOOL_STATE,
  annotatedInstruction,
  hasMarks,
  renderAnnotatedPng,
  reservedForSuffix,
  toolReducer,
  type ToolAction,
  type ToolState,
} from "./annotate";
import {
  addImages,
  afterEdit,
  canSubmit,
  editModelFor,
  editSources,
  maxEditImages,
  regionToolsAvailable,
  removeImage,
  setBase,
  stagedImage,
  type EditImage,
  type StageOutcome,
  type StagedEditSource,
} from "./imageEdit";

export type EditStage = "starting" | "uploading" | "saving";

/// A problem to show in the edit panel: an error kind from the core, or the
/// names of files a pick or drop could not use.
export type EditProblem =
  | { kind: "error"; code: string }
  | { kind: "rejected"; files: { name: string; kind: string }[]; overflow: number };

interface Session {
  /// The conversation the results land in; null until the first edit of a
  /// session started on the blank chat.
  conversationId: number | null;
  images: EditImage[];
}

interface Job {
  conversationId: number;
  instruction: string;
}

export interface ImageEditOptions {
  profileId: string | null;
  activeConversationId: number | null;
  /// Creates the conversation on the blank chat (the composer's own helper).
  ensureConversation: () => Promise<number | null>;
  /// An edit started (true) or ended before any event (false).
  onJob: (conversationId: number, running: boolean, instruction: string) => void;
  /// The edit finished: the composer clears the instruction it sent.
  onDone: (instruction: string) => void;
  /// The fixed pointer appended to an annotated instruction.
  annotationSuffix: string;
}

export interface ImageEdit {
  editing: boolean;
  images: EditImage[];
  base: EditImage | null;
  max: number;
  toolsAvailable: boolean;
  tools: ToolState;
  dispatch: (action: ToolAction) => void;
  annotated: boolean;
  /// Characters the annotated suffix takes from the instruction cap.
  reserved: number;
  stage: EditStage | null;
  running: boolean;
  preparing: boolean;
  picking: boolean;
  problem: EditProblem | null;
  dismissProblem: () => void;
  /// The base's natural size (the panel reports it once the image loads).
  setNatural: (size: { width: number; height: number } | null) => void;
  /// "Edit" on an image the chat shows.
  startOn: (path: string, label: string, messageId: number | null) => Promise<void>;
  /// "Edit images" / "Add images": the native multi-select dialog.
  pick: () => Promise<void>;
  makeBase: (path: string) => void;
  remove: (path: string) => void;
  /// Leave the edit mode (not while an edit runs: its result lands here).
  exit: () => void;
  canSubmit: (instruction: string) => boolean;
  /// Run the edit; true when the job started.
  submit: (instruction: string) => Promise<boolean>;
  /// Stop the running edit.
  cancel: () => Promise<void>;
}

export function useImageEdit({
  profileId,
  activeConversationId,
  ensureConversation,
  onJob,
  onDone,
  annotationSuffix,
}: ImageEditOptions): ImageEdit {
  const [session, setSessionState] = useState<Session | null>(null);
  // The current session, readable synchronously (event handlers, pickers).
  const sessionRef = useRef<Session | null>(null);
  const setSession = useCallback((next: Session | null | ((prev: Session | null) => Session | null)): void => {
    const value = typeof next === "function" ? next(sessionRef.current) : next;
    sessionRef.current = value;
    setSessionState(value);
  }, []);
  const [stage, setStage] = useState<EditStage | null>(null);
  const [preparing, setPreparing] = useState(false);
  const [picking, setPicking] = useState(false);
  const [problem, setProblem] = useState<EditProblem | null>(null);
  const [tools, dispatch] = useReducer(toolReducer, INITIAL_TOOL_STATE);
  const [natural, setNatural] = useState<{ width: number; height: number } | null>(null);
  const jobRef = useRef<Job | null>(null);
  const onDoneRef = useRef(onDone);
  onDoneRef.current = onDone;
  // A submit that creates the conversation is in flight: the switch to the
  // new conversation is ours, not the user leaving.
  const adoptingRef = useRef(false);

  const model = editModelFor(profileId ?? "");
  const max = maxEditImages(model);
  const toolsAvailable = regionToolsAvailable(model);
  const images = session?.images ?? [];
  const base = images[0] ?? null;
  const basePath = base?.path ?? null;
  const annotated = toolsAvailable && hasMarks(tools.marks);
  const reserved = annotated ? reservedForSuffix(annotationSuffix) : 0;
  const running = stage !== null;

  // A new base starts unmarked.
  useEffect(() => {
    dispatch({ type: "reset" });
    setNatural(null);
  }, [basePath]);

  const exit = useCallback((): void => {
    if (jobRef.current) return;
    setSession(null);
    setProblem(null);
    setPreparing(false);
  }, [setSession]);

  // Leaving the conversation leaves the edit mode (an edit already running
  // still lands in its own conversation; the chat reports its outcome).
  useEffect(() => {
    const prev = sessionRef.current;
    if (!prev || prev.conversationId === activeConversationId) return;
    if (prev.conversationId === null && adoptingRef.current && activeConversationId !== null) {
      setSession({ ...prev, conversationId: activeConversationId });
      return;
    }
    jobRef.current = null;
    setStage(null);
    setSession(null);
    setProblem(null);
  }, [activeConversationId, setSession]);

  // Drops on the chat window go to the edit tray while editing.
  const editing = session !== null;
  useEffect(() => {
    void invoke("image_edit_drop_target", { accepting: editing }).catch(() => {});
  }, [editing]);
  useEffect(
    () => () => {
      void invoke("image_edit_drop_target", { accepting: false }).catch(() => {});
    },
    [],
  );

  const addOutcome = useCallback(
    (outcome: StageOutcome, conversationId: number | null): void => {
      const start = sessionRef.current ?? { conversationId, images: [] };
      const added = addImages(start.images, outcome.staged.map(stagedImage), max);
      if (added.images.length > 0) setSession({ ...start, images: added.images });
      const tooMany = outcome.rejected.filter((r) => r.kind === "too_many_images").length;
      const files = outcome.rejected.filter((r) => r.kind !== "too_many_images");
      const left = added.overflow.length + tooMany;
      setProblem(files.length > 0 || left > 0 ? { kind: "rejected", files, overflow: left } : null);
    },
    [max, setSession],
  );

  useEffect(() => {
    if (!editing) return;
    const unlisten = listen<StageOutcome>("image_edit://dropped", (event) => {
      if (jobRef.current) return;
      addOutcome(event.payload, null);
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [editing, addOutcome]);

  const endJob = useCallback((): void => {
    jobRef.current = null;
    setStage(null);
  }, []);

  // The image events of this mode's own edit.
  useEffect(() => {
    const mine = (conversationId: number): Job | null =>
      jobRef.current?.conversationId === conversationId ? jobRef.current : null;
    const unlistens: Promise<UnlistenFn>[] = [
      listen<{ conversation_id: number; stage: string }>("images://progress", (event) => {
        if (!mine(event.payload.conversation_id)) return;
        const next = event.payload.stage;
        if (next === "uploading" || next === "saving") setStage(next);
      }),
      listen<{ conversation_id: number; media_path: string }>("images://done", (event) => {
        const { conversation_id: conversationId, media_path: mediaPath } = event.payload;
        const job = mine(conversationId);
        if (!job) return;
        endJob();
        onDoneRef.current(job.instruction);
        // The core persisted the row before `done`: link the next edit to it.
        void invoke<ChatMessageRow[]>("messages_list", { conversationId })
          .then((rows) => rows.find((row) => row.media_path === mediaPath)?.id ?? null)
          .catch(() => null)
          .then((messageId) => {
            const result: EditImage = { path: mediaPath, label: job.instruction, messageId };
            setSession((prev) =>
              prev && prev.conversationId === conversationId ? { ...prev, images: afterEdit(prev.images, result) } : prev,
            );
          });
      }),
      // The chat shows job errors (inline, like any image job).
      listen<{ conversation_id: number; kind: string }>("images://error", (event) => {
        if (mine(event.payload.conversation_id)) endJob();
      }),
      listen<{ conversation_id: number }>("images://stopped", (event) => {
        if (mine(event.payload.conversation_id)) endJob();
      }),
    ];
    return () => {
      unlistens.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, [endJob, setSession]);

  const startOn = useCallback(
    async (path: string, label: string, messageId: number | null): Promise<void> => {
      if (jobRef.current || !profileId) return;
      const conversationId = activeConversationId;
      setProblem(null);
      setPreparing(true);
      setSession({ conversationId, images: [] });
      try {
        const ready = await invoke<StagedEditSource>("image_edit_stage", { profileId, path });
        setSession((prev) =>
          prev && prev.conversationId === conversationId
            ? { ...prev, images: [{ path: ready.path, label: ready.path === path ? label : ready.name, messageId }] }
            : prev,
        );
      } catch (err) {
        setProblem({ kind: "error", code: String(err) });
      } finally {
        setPreparing(false);
      }
    },
    [profileId, activeConversationId, setSession],
  );

  const pick = useCallback(async (): Promise<void> => {
    if (jobRef.current || !profileId) return;
    setPicking(true);
    try {
      const outcome = await invoke<StageOutcome>("image_edit_pick", { profileId });
      addOutcome(outcome, activeConversationId);
    } catch (err) {
      setProblem({ kind: "error", code: String(err) });
    } finally {
      setPicking(false);
    }
  }, [profileId, activeConversationId, addOutcome]);

  const makeBase = useCallback((path: string): void => {
    if (jobRef.current) return;
    setSession((prev) => (prev ? { ...prev, images: setBase(prev.images, path) } : prev));
  }, [setSession]);

  const remove = useCallback((path: string): void => {
    if (jobRef.current) return;
    setSession((prev) => (prev ? { ...prev, images: removeImage(prev.images, path) } : prev));
  }, [setSession]);

  const submit = useCallback(
    async (instruction: string): Promise<boolean> => {
      const text = instruction.trim();
      if (!session || !base || !canSubmit(images, text, running || preparing, reserved)) return false;
      // Snapshot what is on screen when the user sends.
      const marks = annotated ? tools.marks : null;
      const size = natural;
      const sources = editSources(images, max);
      const parent = base.messageId;
      setProblem(null);
      setStage("starting");
      let conversationId = session.conversationId;
      try {
        if (marks && (!size || size.width <= 0 || size.height <= 0)) throw new Error("protocol");
        if (conversationId === null) {
          adoptingRef.current = true;
          try {
            conversationId = await ensureConversation();
          } finally {
            adoptingRef.current = false;
          }
          if (conversationId === null) throw new Error("protocol");
          const created = conversationId;
          setSession((prev) => (prev ? { ...prev, conversationId: created } : prev));
        }
        let annotationPath: string | null = null;
        if (marks && size) {
          const png = await renderAnnotatedPng(convertFileSrc(base.path), size, marks).catch(() => {
            throw new Error("protocol");
          });
          const staged = await invoke<StagedEditSource>("image_edit_stage_annotation", { profileId, pngBase64: png });
          annotationPath = staged.path;
        }
        jobRef.current = { conversationId, instruction: text };
        onJob(conversationId, true, text);
        await invoke("edit_images", {
          conversationId,
          parentMessageId: parent,
          instruction: annotationPath ? annotatedInstruction(text, annotationSuffix) : text,
          sourcePaths: sources,
          ...(annotationPath ? { annotationPath } : {}),
        });
        return true;
      } catch (err) {
        // Refused before the job started: no event will follow.
        if (conversationId !== null && jobRef.current) onJob(conversationId, false, text);
        endJob();
        // The instruction, the images and the marks stay for a retry.
        setProblem({ kind: "error", code: err instanceof Error ? err.message : String(err) });
        return false;
      }
    },
    [
      session,
      base,
      images,
      max,
      running,
      preparing,
      reserved,
      annotated,
      tools.marks,
      natural,
      ensureConversation,
      profileId,
      onJob,
      annotationSuffix,
      endJob,
      setSession,
    ],
  );

  const cancel = useCallback(async (): Promise<void> => {
    const job = jobRef.current;
    if (!job) return;
    try {
      await invoke("image_cancel", { conversationId: job.conversationId });
    } catch (err) {
      setProblem({ kind: "error", code: String(err) });
    }
  }, []);

  return {
    editing,
    images,
    base,
    max,
    toolsAvailable,
    tools,
    dispatch,
    annotated,
    reserved,
    stage,
    running,
    preparing,
    picking,
    problem,
    dismissProblem: () => setProblem(null),
    setNatural,
    startOn,
    pick,
    makeBase,
    remove,
    exit,
    canSubmit: (instruction: string) => canSubmit(images, instruction, running || preparing || picking, reserved),
    submit,
    cancel,
  };
}
