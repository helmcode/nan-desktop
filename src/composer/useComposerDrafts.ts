import { useCallback, useLayoutEffect, useRef, useState, type SetStateAction } from "react";
import { titleFromFirstMessage } from "../chat/conversationList";
import type { VideoAskContext } from "../video/api";

type Draft = {
  key: string;
  conversationId: number | null;
  composerText: string;
  videoText: string;
  videoAsk: VideoAskContext | null;
};

const INITIAL: Draft = {
  key: "initial", conversationId: null, composerText: "", videoText: "", videoAsk: null,
};

type State = { activeKey: string; drafts: Draft[] };

export function useComposerDrafts() {
  const sequence = useRef(0);
  const [{ activeKey, drafts }, setState] = useState<State>({ activeKey: INITIAL.key, drafts: [INITIAL] });
  const draft = drafts.find(item => item.key === activeKey) ?? INITIAL;
  const listUnsavedDrafts = (firstFileName: (key: string) => string | undefined) => drafts.flatMap(item => {
    if (item.key === activeKey || item.conversationId !== null) return [];
    const text = item.videoAsk ? item.videoText || item.videoAsk.title || "" : item.composerText;
    const title = text.trim() || firstFileName(item.key) || "";
    if (!title && !item.videoAsk) return [];
    return [{ key: item.key, title: titleFromFirstMessage(title) }];
  });

  // Message loads can finish before React commits the selection. The same
  // goes for the drafts: a deletion reported by the account can arrive in
  // the same tick as the adoption of the first conversation.
  const activeConvRef = useRef<number | null>(null);
  const currentKey = useRef(activeKey);
  const draftsRef = useRef(drafts);
  useLayoutEffect(() => {
    currentKey.current = activeKey;
    activeConvRef.current = draft.conversationId;
    draftsRef.current = drafts;
  }, [activeKey, draft.conversationId, drafts]);
  const isCurrentDraft = useCallback(() => currentKey.current === activeKey, [activeKey]);

  // A local key stays with the draft across its first send, even if the
  // conversation ID is later reused for a different chat.
  const selectDraft = useCallback((target: number | string | null) => {
    activeConvRef.current = typeof target === "number" ? target : null;
    const key = `draft-${++sequence.current}`;
    setState(prev => {
      if (typeof target === "string") return { ...prev, activeKey: target };
      const existing = target === null ? null : prev.drafts.find(item => item.conversationId === target);
      if (existing) return { ...prev, activeKey: existing.key };
      return { activeKey: key, drafts: [...prev.drafts, { ...INITIAL, key, conversationId: target }] };
    });
  }, []);

  const discardDraft = useCallback((id: number) => {
    setState(prev => ({ ...prev, drafts: prev.drafts.filter(item => item.conversationId !== id) }));
    return drafts.find(item => item.conversationId === id)?.key;
  }, [drafts]);

  // A conversation another device deleted. Its draft keeps its key, text and
  // files: `keep` turns it into an unsaved new chat, otherwise it goes away
  // (the non-open chat's, or the open one with nothing to keep, which leaves
  // a fresh blank draft on screen). Returns the draft's key, when it had one.
  const releaseDraft = useCallback((id: number, keep: boolean): string | null => {
    const item = draftsRef.current.find(draft => draft.conversationId === id);
    if (keep && !item) {
      // Nothing was typed there, but a queued message may still be moved in.
      const key = `draft-${++sequence.current}`;
      setState(prev => ({ ...prev, drafts: [...prev.drafts, { ...INITIAL, key }] }));
      return key;
    }
    if (item && currentKey.current === item.key) activeConvRef.current = null;
    if (keep) {
      setState(prev => ({
        ...prev,
        drafts: prev.drafts.map(draft => draft.conversationId === id ? { ...draft, conversationId: null } : draft),
      }));
      return item?.key ?? null;
    }
    const replacement = `draft-${++sequence.current}`;
    setState(prev => {
      const rest = prev.drafts.filter(draft => draft.conversationId !== id);
      if (item && currentKey.current === item.key) {
        return { activeKey: replacement, drafts: [...rest, { ...INITIAL, key: replacement }] };
      }
      return { ...prev, drafts: rest };
    });
    return item?.key ?? null;
  }, [drafts]);

  /// The draft of a conversation, by key.
  const draftKeyFor = useCallback((id: number): string | null =>
    draftsRef.current.find(draft => draft.conversationId === id)?.key ?? null, []);

  /// The draft's own text, if it had one (a video request counts).
  const draftText = useCallback((id: number): string => {
    const item = draftsRef.current.find(draft => draft.conversationId === id);
    if (!item) return "";
    return item.videoAsk ? item.videoText || item.videoAsk.title || "" : item.composerText;
  }, []);

  /// A fresh blank unsaved draft (a deleted chat's files past the tray
  /// limit). It shows in Recents once something names it.
  const newUnsavedDraft = useCallback((): string => {
    const key = `draft-${++sequence.current}`;
    setState(prev => ({ ...prev, drafts: [...prev.drafts, { ...INITIAL, key }] }));
    return key;
  }, []);

  /// Add text to a draft that is not on screen (a deleted chat's queue).
  const appendToDraft = useCallback((key: string, text: string) => {
    if (!text.trim()) return;
    setState(prev => ({
      ...prev,
      drafts: prev.drafts.map(item => {
        if (item.key !== key) return item;
        const field = item.videoAsk ? "videoText" : "composerText";
        const previous = item[field].trimEnd();
        return { ...item, [field]: previous ? `${previous}\n\n${text}` : text };
      }),
    }));
  }, []);

  const adoptDraft = useCallback((id: number, key = INITIAL.key) => {
    if (currentKey.current === key) activeConvRef.current = id;
    draftsRef.current = draftsRef.current.map(item => item.key === key ? { ...item, conversationId: id } : item);
    setState(prev => ({
      ...prev, drafts: prev.drafts.map(item => item.key === key ? { ...item, conversationId: id } : item),
    }));
  }, []);

  // Async work writes to the latest contents of the originating draft.
  // Removing the draft also drops any outstanding writes to it.
  const update = useCallback((change: (current: Draft) => Draft) => {
    setState(prev => ({
      ...prev,
      drafts: prev.drafts.map(item => item.key === activeKey ? change(item) : item),
    }));
  }, [activeKey]);

  const setPlainComposer = useCallback((value: SetStateAction<string>) => {
    update(current => ({
      ...current, composerText: typeof value === "function" ? value(current.composerText) : value,
    }));
  }, [update]);
  const setVideoText = useCallback((value: SetStateAction<string>) => {
    update(current => ({
      ...current, videoText: typeof value === "function" ? value(current.videoText) : value,
    }));
  }, [update]);
  const clearVideoDraft = useCallback(() => {
    update(current => ({ ...current, videoAsk: null, videoText: "" }));
  }, [update]);

  const insertVideo = useCallback((text: string, context: VideoAskContext, image: boolean, prepend: boolean) => {
    update(current => {
      const preserveImage = !current.videoAsk && image;
      const previous = current.videoAsk ? current.videoText : preserveImage ? "" : current.composerText;
      return {
        ...current,
        composerText: current.videoAsk || preserveImage ? current.composerText : "",
        videoAsk: context,
        videoText: !previous.trim() ? text : prepend ? `${text}\n${previous}` : `${previous.trimEnd()}\n${text}`,
      };
    });
  }, [update]);

  const appendDictation = useCallback((text: string) => {
    update(current => {
      const field = current.videoAsk ? "videoText" : "composerText";
      const previous = current[field].trimEnd();
      return { ...current, [field]: previous ? `${previous} ${text}` : text };
    });
  }, [update]);

  const setComposer = draft.videoAsk ? setVideoText : setPlainComposer;
  return {
    activeConvId: draft.conversationId, activeConvRef, activeKey, listUnsavedDrafts, selectDraft, adoptDraft, discardDraft, isCurrentDraft,
    releaseDraft, draftKeyFor, draftText, appendToDraft, newUnsavedDraft,
    composerText: draft.composerText, videoText: draft.videoText, videoAsk: draft.videoAsk,
    setPlainComposer, setComposer, clearVideoDraft, insertVideo, appendDictation,
  };
}
