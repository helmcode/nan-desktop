// The chat's image edit mode: which images the edit takes (base first, then
// references), the region marks, and the edit job. The instruction is typed
// in the chat composer; `submit` runs the existing edit core:
//
// - `image_edit_stage` makes an image the chat shows ready to edit (the
//   app's own images as they are; a user file from a working folder as a
//   staged copy, through the folder grants);
// - `image_edit_pick` opens the NATIVE multi-select dialog in the core and
//   stages only the chosen files (any folder, no grant needed), at most as
//   many as the tray still takes;
// - files dropped on the chat window while editing arrive staged by the core
//   as `image_edit://dropped` (the paths come from the native drop event);
// - `image_edit_stage_annotation` stores the marked copy (base + magenta
//   marks) and `edit_images` runs the edit and persists the result as a chat
//   message, so it shows in this conversation like any other image.
//
// After a successful edit the result becomes the base for the next
// iteration. The errors of the edit mode's own job show in the edit panel
// (`takeError`, fed by the chat's `images://error` listener); every other
// image error stays in the chat.
// Every session has a generation number: an `await` inside `submit` that
// resumes after the user left (another chat, Esc) never starts a job for
// the session that is gone.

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
  LEGACY_SERVER_MAX_IMAGES,
  addImages as addToImages,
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

/// The error code the panel shows for a 400 on a request with more images
/// than servers before the 6-image deploy take.
export const TOO_MANY_FOR_SERVER = "too_many_for_server";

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
  /// Images on the wire (the marked copy included).
  sent: number;
}

export interface ImageEditOptions {
  profileId: string | null;
  activeConversationId: number | null;
  /// The chat (and so the edit mode) is on screen: drops go to the edit
  /// tray only then.
  visible: boolean;
  /// Creates the conversation on the blank chat (the composer's own helper).
  ensureConversation: () => Promise<number | null>;
  /// An edit started (true) or ended before any event (false).
  onJob: (conversationId: number, running: boolean, instruction: string) => void;
  /// The edit finished: the composer clears the instruction it sent.
  onDone: (instruction: string) => void;
  /// The fixed pointer appended to an annotated instruction.
  annotationSuffix: string;
  /// The edit mode closed (Esc, the X, another chat) holding `images`;
  /// `used` says whether an edit ran in this session. The chat gives back
  /// the attached images it lent only when none was used.
  onRelease?: (images: EditImage[], conversationId: number | null, used: boolean) => void;
  /// Images that left the edit while it stays open (removed with their X,
  /// or the base replaced by another "Edit").
  onDrop?: (images: EditImage[]) => void;
  /// `edit_images` refused because the conversation is gone (deleted on
  /// another device while the request was starting): the images the edit
  /// borrowed from the composer's tray go to the unsent draft the deletion
  /// opens; images picked for the edit are not attachments, so only their
  /// originals stay on disk. The instruction is the composer's own text, so
  /// it stays with that draft. Nothing is sent by itself.
  onGone?: (images: EditImage[], conversationId: number) => void;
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
  /// Images the app already owns (the composer's attached images); returns
  /// how many were taken.
  addImages: (images: EditImage[]) => number;
  makeBase: (path: string) => void;
  remove: (path: string) => void;
  /// Leave the edit mode (not while an edit runs: its result lands here).
  exit: () => void;
  canSubmit: (instruction: string) => boolean;
  /// Run the edit; true when the job started.
  submit: (instruction: string) => Promise<boolean>;
  /// An `images://error` for `conversationId`: true when it was this edit
  /// mode's own job and the panel shows it (the chat then does not).
  takeError: (conversationId: number, kind: string) => boolean;
  /// The edit mode is open on this conversation.
  isOpenOn: (conversationId: number) => boolean;
  /// The images of the edit open on this conversation as they are now, not
  /// as last drawn (one added a moment ago counts); `null` when none is.
  imagesOn: (conversationId: number) => readonly EditImage[] | null;
}

export function useImageEdit({
  profileId,
  activeConversationId,
  visible,
  ensureConversation,
  onJob,
  onDone,
  annotationSuffix,
  onRelease,
  onDrop,
  onGone,
}: ImageEditOptions): ImageEdit {
  const [session, setSessionState] = useState<Session | null>(null);
  // The current session, readable synchronously (event handlers, pickers).
  const sessionRef = useRef<Session | null>(null);
  // Bumped whenever the session is replaced or closed (not when it only
  // changes its images or adopts the conversation its first edit created).
  const genRef = useRef(0);
  const setSession = useCallback((next: Session | null | ((prev: Session | null) => Session | null)): void => {
    const value = typeof next === "function" ? next(sessionRef.current) : next;
    sessionRef.current = value;
    setSessionState(value);
  }, []);
  const replaceSession = useCallback(
    (next: Session | null): void => {
      genRef.current += 1;
      setSession(next);
    },
    [setSession],
  );
  const [stage, setStage] = useState<EditStage | null>(null);
  const [preparing, setPreparing] = useState(false);
  const [picking, setPicking] = useState(false);
  const [problem, setProblem] = useState<EditProblem | null>(null);
  const [tools, dispatch] = useReducer(toolReducer, INITIAL_TOOL_STATE);
  const [natural, setNatural] = useState<{ width: number; height: number } | null>(null);
  const jobRef = useRef<Job | null>(null);
  const onDoneRef = useRef(onDone);
  const onReleaseRef = useRef(onRelease);
  const onDropRef = useRef(onDrop);
  const onGoneRef = useRef(onGone);
  useEffect(() => {
    onDoneRef.current = onDone;
    onReleaseRef.current = onRelease;
    onDropRef.current = onDrop;
    onGoneRef.current = onGone;
  });
  // An edit FINISHED since the edit mode opened (its images belong to it
  // now; a failed or stopped edit does not count).
  const usedRef = useRef(false);
  /// Close the session, handing its images back to whoever lent them.
  const closeSession = useCallback((): void => {
    const prev = sessionRef.current;
    const used = usedRef.current;
    usedRef.current = false;
    replaceSession(null);
    if (prev && prev.images.length > 0) onReleaseRef.current?.(prev.images, prev.conversationId, used);
  }, [replaceSession]);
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
    closeSession();
    setProblem(null);
    setPreparing(false);
  }, [closeSession]);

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
    closeSession();
    setProblem(null);
    setPreparing(false);
  }, [activeConversationId, setSession, closeSession]);

  // Drops on the chat window go to the edit tray while it is on screen,
  // staged by the core up to the room it has left.
  const editing = session !== null;
  const room = Math.max(0, max - images.length);
  useEffect(() => {
    void invoke("image_edit_drop_target", { accepting: editing && visible, room }).catch(() => {});
  }, [editing, visible, room]);
  useEffect(
    () => () => {
      void invoke("image_edit_drop_target", { accepting: false, room: 0 }).catch(() => {});
    },
    [],
  );

  const addOutcome = useCallback(
    (outcome: StageOutcome, conversationId: number | null): void => {
      const start = sessionRef.current ?? { conversationId, images: [] };
      const added = addToImages(start.images, outcome.staged.map(stagedImage), max);
      if (added.images.length > 0) {
        if (sessionRef.current) setSession({ ...start, images: added.images });
        else replaceSession({ ...start, images: added.images });
      }
      const tooMany = outcome.rejected.filter((r) => r.kind === "too_many_images").length;
      const files = outcome.rejected.filter((r) => r.kind !== "too_many_images");
      const left = added.overflow.length + tooMany;
      setProblem(files.length > 0 || left > 0 ? { kind: "rejected", files, overflow: left } : null);
    },
    [max, setSession, replaceSession],
  );

  // Dropped files join the edit, also while an edit runs (that edit already
  // took its snapshot; they are there for the next one).
  useEffect(() => {
    if (!editing) return;
    const unlisten = listen<StageOutcome>("image_edit://dropped", (event) => {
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
        // Only a finished edit uses its images (a failed one does not).
        usedRef.current = true;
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
      // References gathered in this chat stay; the clicked image is the base.
      const prev = sessionRef.current;
      const same = prev !== null && prev.conversationId === conversationId;
      const keep = same ? prev.images.slice(1) : [];
      // The previous base leaves the edit.
      if (same && prev.images[0]) onDropRef.current?.([prev.images[0]]);
      setProblem(null);
      setPreparing(true);
      replaceSession({ conversationId, images: keep });
      const gen = genRef.current;
      try {
        const ready = await invoke<StagedEditSource>("image_edit_stage", { profileId, path });
        if (genRef.current !== gen) return;
        const chosen: EditImage = ready.path === path
          ? { path, label, messageId }
          : { ...stagedImage(ready), messageId };
        setSession((cur) =>
          cur ? { ...cur, images: addToImages([chosen], cur.images, max).images } : cur,
        );
      } catch (err) {
        if (genRef.current === gen) setProblem({ kind: "error", code: String(err) });
      } finally {
        if (genRef.current === gen) setPreparing(false);
      }
    },
    [profileId, activeConversationId, max, setSession, replaceSession],
  );

  const pick = useCallback(async (): Promise<void> => {
    if (!profileId) return;
    setPicking(true);
    try {
      const taken = sessionRef.current?.images.length ?? 0;
      const outcome = await invoke<StageOutcome>("image_edit_pick", { profileId, room: Math.max(0, max - taken) });
      addOutcome(outcome, activeConversationId);
    } catch (err) {
      setProblem({ kind: "error", code: String(err) });
    } finally {
      setPicking(false);
    }
  }, [profileId, max, activeConversationId, addOutcome]);

  const addImages = useCallback(
    (incoming: EditImage[]): number => {
      const cur = sessionRef.current;
      if (!cur) return 0;
      const added = addToImages(cur.images, incoming, max);
      setSession({ ...cur, images: added.images });
      return incoming.length - added.overflow.length;
    },
    [max, setSession],
  );

  const makeBase = useCallback(
    (path: string): void => {
      if (jobRef.current) return;
      setSession((prev) => (prev ? { ...prev, images: setBase(prev.images, path) } : prev));
    },
    [setSession],
  );

  const remove = useCallback(
    (path: string): void => {
      if (jobRef.current) return;
      const gone = sessionRef.current?.images.filter((image) => image.path === path) ?? [];
      setSession((prev) => (prev ? { ...prev, images: removeImage(prev.images, path) } : prev));
      if (gone.length > 0) onDropRef.current?.(gone);
    },
    [setSession],
  );

  const submit = useCallback(
    async (instruction: string): Promise<boolean> => {
      const text = instruction.trim();
      if (!session || !base || !canSubmit(images, text, running || preparing || picking, reserved)) return false;
      // Snapshot what is on screen when the user sends.
      const marks = annotated ? tools.marks : null;
      const size = natural;
      const sources = editSources(images, max);
      const parent = base.messageId;
      const gen = genRef.current;
      // The user left while an await ran: never start that job.
      const gone = (): boolean => genRef.current !== gen;
      setProblem(null);
      setStage("starting");
      let conversationId = session.conversationId;
      let started = false;
      try {
        if (marks && (!size || size.width <= 0 || size.height <= 0)) throw new Error("protocol");
        if (conversationId === null) {
          adoptingRef.current = true;
          try {
            conversationId = await ensureConversation();
          } finally {
            adoptingRef.current = false;
          }
          if (gone()) return false;
          if (conversationId === null) throw new Error("protocol");
          const created = conversationId;
          setSession((prev) => (prev ? { ...prev, conversationId: created } : prev));
        }
        let annotationPath: string | null = null;
        if (marks && size) {
          const png = await renderAnnotatedPng(convertFileSrc(base.path), size, marks).catch(() => {
            throw new Error("protocol");
          });
          if (gone()) return false;
          const staged = await invoke<StagedEditSource>("image_edit_stage_annotation", { profileId, pngBase64: png });
          if (gone()) return false;
          annotationPath = staged.path;
        }
        jobRef.current = { conversationId, instruction: text, sent: sources.length + (annotationPath ? 1 : 0) };
        onJob(conversationId, true, text);
        started = true;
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
        if (started && conversationId !== null) onJob(conversationId, false, text);
        if (gone()) return false;
        endJob();
        // The conversation was deleted on another device while the request
        // was starting: nothing was edited. The images go to the unsent
        // draft the deletion opens (the instruction is that draft's own
        // text), with the notice that says so; the edit mode ends instead of
        // asking for a retry into an id that is gone.
        if (conversationId !== null && String(err) === "conversation_gone") {
          onGoneRef.current?.(images, conversationId);
          closeSession();
          setProblem(null);
          return false;
        }
        // The instruction, the images and the marks stay for a retry.
        setProblem({ kind: "error", code: err instanceof Error ? err.message : String(err) });
        return false;
      } finally {
        // A submit abandoned mid-way leaves no "starting" behind.
        if (gone() && !jobRef.current) setStage(null);
      }
    },
    [
      session,
      base,
      images,
      max,
      running,
      preparing,
      picking,
      reserved,
      annotated,
      tools.marks,
      natural,
      ensureConversation,
      profileId,
      onJob,
      annotationSuffix,
      endJob,
      closeSession,
      setSession,
    ],
  );

  // `images://error` comes through the chat's own listener (one listener,
  // so there is no ordering between two): the edit mode takes the errors of
  // ITS job and shows them in the panel, keeping the images, the marks and
  // the instruction for a retry; any other image job's error (an edit left
  // running before the user came back, an image being created) stays the
  // chat's.
  const imagesOn = useCallback((conversationId: number): readonly EditImage[] | null => {
    const current = sessionRef.current;
    return current?.conversationId === conversationId ? current.images : null;
  }, []);
  const isOpenOn = useCallback((conversationId: number): boolean => imagesOn(conversationId) !== null, [imagesOn]);

  const takeError = useCallback(
    (conversationId: number, kind: string): boolean => {
      const job = jobRef.current?.conversationId === conversationId ? jobRef.current : null;
      if (!job) return false;
      endJob();
      if (kind === "unauthorized") return false; // the chat asks to sign in again
      // A server from before the 6-image deploy answers 400 to more than
      // 3 images: say what to do instead of "try another instruction".
      const code = kind === "invalid_request" && job.sent > LEGACY_SERVER_MAX_IMAGES ? TOO_MANY_FOR_SERVER : kind;
      setProblem({ kind: "error", code });
      return true;
    },
    [endJob],
  );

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
    addImages,
    makeBase,
    remove,
    exit,
    canSubmit: (instruction: string) => canSubmit(images, instruction, running || preparing || picking, reserved),
    submit,
    takeError,
    isOpenOn,
    imagesOn,
  };
}
