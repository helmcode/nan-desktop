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

  const currentKey = useRef(activeKey);
  // Message loads can finish before React commits a draft selection.
  const activeConvRef = useRef<number | null>(null);
  useLayoutEffect(() => {
    // Selection and the first send can commit together.
    currentKey.current = activeKey;
    activeConvRef.current = draft.conversationId;
  }, [activeKey, draft.conversationId]);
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

  const adoptDraft = useCallback((id: number, key = INITIAL.key) => {
    if (currentKey.current === key) activeConvRef.current = id;
    setState(prev => ({
      ...prev, drafts: prev.drafts.map(item => item.key === key ? { ...item, conversationId: id } : item),
    }));
  }, []);

  // Async work writes to the latest contents of the originating draft.
  // Removing the draft also drops any outstanding writes to it.
  const update = useCallback((change: (current: Draft) => Draft) => {
    setState(prev => ({
      ...prev, drafts: prev.drafts.map(item => item.key === activeKey ? change(item) : item),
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
    composerText: draft.composerText, videoText: draft.videoText, videoAsk: draft.videoAsk,
    setPlainComposer, setComposer, clearVideoDraft, insertVideo, appendDictation,
  };
}
