import { useEffect, useRef, useState } from "react";
import type { ComposerAttachments } from "../chat/useComposerAttachments";
import type { PendingAttachment } from "../chat/attachments";
import type { useProjectWorkspace } from "./useProjectWorkspace";
import type { Project } from "./store";
import { resolveFolder } from "./api";

type Pending = { scope: string; project: Project; chat: number; text: string; files: PendingAttachment[] };

export function useProjectHome(space: ReturnType<typeof useProjectWorkspace>, page: string | undefined,
  attach: ComposerAttachments, select: (id: number) => void, chat: number | null, grant: string | null,
  send: (text: string, continuation: boolean, files: PendingAttachment[]) => Promise<boolean>,
  restore: (text: string, files: PendingAttachment[]) => void) {
  const drafts = useRef(new Map<string, string>());
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const starting = useRef(false);
  const pending = useRef<Pending | null>(null);
  const key = JSON.stringify([space.scope, page]);
  const [draft, setDraft] = useState({ key, text: "" });
  const text = draft.key === key ? draft.text : drafts.current.get(key) ?? "";
  function change(text: string) {
    drafts.current.set(key, text);
    setDraft({ key, text });
  }
  async function submit(project: Project) {
    if (starting.current || (!text.trim() && !attach.items.length) || attach.reading || !attach.validate()) return;
    starting.current = true;
    setBusy(true);
    setFailed(false);
    let started = false;
    try {
      if (project.folderGrantId && await resolveFolder(space.profile, project.id) !== project.folderGrantId) return;
      await space.start(project, id => {
        pending.current = { scope: space.scope, project, chat: id, text, files: attach.takeAll() };
        started = true;
        change("");
        select(id);
      });
    } catch {
      setFailed(true);
    } finally {
      starting.current = false;
      setBusy(false);
      setFailed(!started);
    }
  }

  useEffect(() => {
    const turn = pending.current;
    if (!turn) return;
    if (space.scope !== turn.scope || chat !== turn.chat || space.project?.id !== turn.project.id) {
      pending.current = null;
      return;
    }
    if (turn.project.folderGrantId && !grant && !space.resolved) return;
    pending.current = null;
    if (turn.project.folderGrantId && !grant) return restore(turn.text, turn.files);
    void send(turn.text, false, turn.files).then(sent => {
      if (!sent) restore(turn.text, turn.files);
    });
  }, [space, chat, grant, send, restore]);
  return { text, change, busy, failed, submit, attach };
}
