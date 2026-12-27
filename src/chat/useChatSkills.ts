import { useEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import type { ChatMessageRow } from "../types";
import { listChatCandidates, type ChatCandidate } from "../skills/api";
import type { SkillFormDraft } from "../skills/SkillsView";
import type { Skill } from "../skills/skills";

type Drafts = Map<number, SkillFormDraft>;
type Options = {
  messages: ChatMessageRow[];
  activeConvId: number | null;
  activeConvRef: RefObject<number | null>;
  streamingActive: boolean;
  projectId: string | null;
  grantId: string | null;
  activeSkill: Skill | null | undefined;
  readySkillDrafts: Drafts;
  setReadySkillDrafts: Dispatch<SetStateAction<Drafts>>;
  installed: (skill: Skill, destination: string | null, use: boolean) => void;
};

export function useChatSkills({
  messages, activeConvId: id, activeConvRef, streamingActive, projectId, grantId,
  activeSkill, readySkillDrafts, setReadySkillDrafts, installed,
}: Options) {
  const [results, setResults] = useState<{ id: number; items: ChatCandidate[] }>();
  const current = useRef(activeSkill?.id);
  current.current = activeSkill?.id;
  useEffect(() => {
    if (id === null || !messages.some(m => m.artifacts?.some(a => a.kind === "file"))) {
      setResults(undefined);
      return;
    }
    if (streamingActive) return;
    let live = true;
    void listChatCandidates(id).then(items => {
      if (live) setResults({ id, items: items ?? [] });
    }).catch(() => { if (live) setResults(undefined); });
    return () => { live = false; };
  }, [id, messages, streamingActive]);

  const draft = id !== null && !streamingActive ? readySkillDrafts.get(id) : undefined;
  return {
    candidates: results?.id === id && results ? results.items : [],
    suggestion: draft?.distilled ? draft : undefined,
    dismiss() {
      if (id === null) return;
      setReadySkillDrafts(prev => {
        if (prev.get(id) !== draft) return prev;
        const next = new Map(prev);
        next.delete(id);
        return next;
      });
    },
    chatProps: id === null ? null : {
      conversationId: id, activeProjectId: projectId, selectedGrantId: grantId,
      activeSkillTitle: activeSkill?.title ?? null,
      onInstalled(skill: Skill, destination: string | null, use: boolean) {
        installed(skill, destination, use && activeConvRef.current === id && current.current === activeSkill?.id);
      },
    },
  };
}
