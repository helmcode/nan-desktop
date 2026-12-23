import { useEffect, useState, type Dispatch, type SetStateAction } from "react";
import type { ChatMessageRow } from "../types";
import { listChatCandidates, type ChatCandidate } from "../skills/api";
import type { SkillFormDraft } from "../skills/SkillsView";

type Drafts = Map<number, SkillFormDraft>;
type Options = {
  messages: ChatMessageRow[];
  activeConvId: number | null;
  streamingActive: boolean;
  readySkillDrafts: Drafts;
  setReadySkillDrafts: Dispatch<SetStateAction<Drafts>>;
};

/** The skills that the open chat offers: the ones its replies wrote to files
 *  and the one that the model wrote with `save_chat_as_skill`. */
export function useChatSkills({
  messages, activeConvId: id, streamingActive, readySkillDrafts, setReadySkillDrafts,
}: Options) {
  const [results, setResults] = useState<{ id: number; items: ChatCandidate[] }>();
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
  };
}
