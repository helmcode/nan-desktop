// The MCP App views open in the side panel: one tab per tool call, in the
// conversation it belongs to. A call of a tool with a view opens its tab
// when it ends; a card's Open button opens it again. Each tab's page is
// served by the core's sandboxed preview and released when the tab closes,
// reloads or the panel goes away. Opening a view closes the file preview:
// the two share the same place. Each tab has its own display mode; every
// tab of a conversation leaves full screen when one of its calls waits for
// the user's approval, so the approval card is never hidden.

import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { releaseSitePreview } from "../../core";
import type { CallCard, CallEvent } from "../callCards";
import { openApp } from "./api";
import { toolInput, toolResult, type DisplayMode, type JsonObject } from "./bridge";

/** Most tabs open at once; the oldest closes past it. */
export const MAX_TABS = 6;

export interface AppTab {
  card: CallEvent;
  /** Bumped on reload, so the frame starts over. */
  version: number;
  url: string | null;
  input: JsonObject;
  result: JsonObject;
  /** The call's tool as the core describes it, once opened. */
  tool: JsonObject | null;
  /** The core no longer keeps the raw result: the view gets the card's
   *  text only. */
  partial: boolean;
  /** Leaving the conversation unmounts the frame and loses its local edits. */
  restored: boolean;
  displayMode: DisplayMode;
  /** Why the view could not be opened. */
  error: string | null;
}

/** A tab as the panel shows it, with a title that tells apart two views
 *  of the same tool. */
export type ShownTab = AppTab & { title: string };

export interface McpApps {
  /** The tabs of the current conversation. */
  tabs: ShownTab[];
  active: ShownTab | null;
  /** The panel shows: the conversation has a view open. */
  shown: boolean;
  open: (card: CallEvent) => void;
  select: (callId: string) => void;
  close: (callId: string) => void;
  /** Close every view of the current conversation. */
  closeAll: () => void;
  reload: (callId: string) => void;
  setDisplayMode: (callId: string, mode: DisplayMode) => void;
  /** Put a view's message in the composer, after what is there. */
  toComposer: (text: string) => void;
}

function release(tab: AppTab | undefined): void {
  if (tab?.url) releaseSitePreview(tab.url);
}

/** A call of a tool with a view that just ended and was not opened yet. */
function freshApps(cards: readonly CallCard[], seen: Set<string>): CallCard[] {
  return cards.filter((card) => card.app && card.status === "done" && !seen.has(card.callId));
}

/** Titles for `tabs`: the tool's name, numbered when two tabs share it. */
function tabTitles(tabs: readonly AppTab[]): string[] {
  return tabs.map((tab, index) => {
    const same = tabs.filter((other) => other.card.tool === tab.card.tool);
    if (same.length < 2) return tab.card.tool;
    const nth = tabs.slice(0, index + 1).filter((other) => other.card.tool === tab.card.tool).length;
    return `${tab.card.tool} (${nth})`;
  });
}

export function useMcpApps(
  cards: readonly CallCard[],
  conversationId: number | null,
  setComposer: Dispatch<SetStateAction<string>>,
  onShow: () => void,
): McpApps {
  const [tabs, setTabs] = useState<AppTab[]>([]);
  const [activeCallId, setActiveCallId] = useState<string | null>(null);
  const tabsRef = useRef(tabs);
  const seen = useRef(new Set<string>());

  const commit = useCallback((next: AppTab[]): void => {
    tabsRef.current = next;
    setTabs(next);
  }, []);

  // Every page still registered is released when the panel goes away.
  useEffect(() => () => tabsRef.current.forEach(release), []);

  const load = useCallback(
    (card: CallEvent, version: number): void => {
      const settle = (change: Partial<AppTab>, url: string | null): void => {
        const current = tabsRef.current.find((tab) => tab.card.callId === card.callId);
        if (!current || current.version !== version) {
          if (url) releaseSitePreview(url);
          return;
        }
        commit(tabsRef.current.map((tab) => (tab.card.callId === card.callId ? { ...tab, ...change } : tab)));
      };
      openApp({ conversationId: card.conversationId, callId: card.callId, connectorId: card.connectorId, tool: card.tool })
        .then((opened) =>
          settle(
            {
              url: opened.url,
              input: toolInput(card, opened.input),
              result: toolResult(card, opened.result),
              tool: opened.tool,
              partial: opened.result === null,
              error: null,
            },
            opened.url,
          ),
        )
        .catch((reason: unknown) => settle({ error: typeof reason === "string" ? reason : "unavailable" }, null));
    },
    [commit],
  );

  const open = useCallback(
    (card: CallEvent): void => {
      seen.current.add(card.callId);
      onShow();
      setActiveCallId(card.callId);
      if (tabsRef.current.some((tab) => tab.card.callId === card.callId)) return;
      const tab: AppTab = {
        card,
        version: 0,
        url: null,
        input: toolInput(card, null),
        result: toolResult(card, null),
        tool: null,
        partial: false,
        restored: false,
        displayMode: "inline",
        error: null,
      };
      const next = [...tabsRef.current, tab];
      next.slice(0, Math.max(0, next.length - MAX_TABS)).forEach(release);
      commit(next.slice(-MAX_TABS));
      load(card, 0);
    },
    [commit, load, onShow],
  );

  const close = useCallback(
    (callId: string): void => {
      release(tabsRef.current.find((tab) => tab.card.callId === callId));
      commit(tabsRef.current.filter((tab) => tab.card.callId !== callId));
    },
    [commit],
  );

  const closeAll = useCallback((): void => {
    const mine = (tab: AppTab): boolean => tab.card.conversationId === conversationId;
    tabsRef.current.filter(mine).forEach(release);
    commit(tabsRef.current.filter((tab) => !mine(tab)));
  }, [commit, conversationId]);

  const reload = useCallback(
    (callId: string): void => {
      const tab = tabsRef.current.find((known) => known.card.callId === callId);
      if (!tab) return;
      release(tab);
      const version = tab.version + 1;
      commit(
        tabsRef.current.map((known) =>
          known.card.callId === callId ? { ...known, version, url: null, error: null, restored: false } : known,
        ),
      );
      load(tab.card, version);
    },
    [commit, load],
  );

  const setDisplayMode = useCallback(
    (callId: string, mode: DisplayMode): void => {
      if (!tabsRef.current.some((tab) => tab.card.callId === callId && tab.displayMode !== mode)) return;
      commit(tabsRef.current.map((tab) => (tab.card.callId === callId ? { ...tab, displayMode: mode } : tab)));
    },
    [commit],
  );

  // Returning to a chat recreates its frames with the initial tool result.
  // Switching tabs inside the same chat keeps the frames mounted.
  useEffect(() => {
    const left = (tab: AppTab) => tab.card.conversationId !== conversationId && !tab.restored;
    if (tabsRef.current.some(left)) {
      commit(tabsRef.current.map((tab) => left(tab) ? { ...tab, restored: true } : tab));
    }
  }, [conversationId, commit]);

  // A call of a tool with a view opens it when it ends, once.
  useEffect(() => {
    const fresh = freshApps(cards, seen.current);
    fresh.forEach((card) => seen.current.add(card.callId));
    const mine = fresh.filter((card) => card.conversationId === conversationId);
    const latest = mine[mine.length - 1];
    if (latest) open(latest);
  }, [cards, conversationId, open]);

  // A call waiting for approval brings every view of its conversation out
  // of full screen, so its approval card shows.
  useEffect(() => {
    const waiting = new Set(cards.filter((card) => card.status === "approval").map((card) => card.conversationId));
    const covered = (tab: AppTab): boolean => tab.displayMode === "fullscreen" && waiting.has(tab.card.conversationId);
    if (!tabsRef.current.some(covered)) return;
    commit(tabsRef.current.map((tab): AppTab => (covered(tab) ? { ...tab, displayMode: "inline" } : tab)));
  }, [cards, commit]);

  // Text for the composer brings every view out of full screen, so the composer shows.
  const toComposer = useCallback(
    (text: string): void => {
      setComposer((prev) => (prev.trim() ? `${prev.trimEnd()}\n${text}` : text));
      if (tabsRef.current.some((tab) => tab.displayMode === "fullscreen")) {
        commit(tabsRef.current.map((tab): AppTab => ({ ...tab, displayMode: "inline" })));
      }
    },
    [commit, setComposer],
  );

  const visible = tabs.filter((tab) => tab.card.conversationId === conversationId);
  const titles = tabTitles(visible);
  const shownTabs = visible.map((tab, index): ShownTab => ({ ...tab, title: titles[index] }));
  const active = shownTabs.find((tab) => tab.card.callId === activeCallId) ?? shownTabs[shownTabs.length - 1] ?? null;
  return {
    tabs: shownTabs,
    active,
    shown: active !== null,
    open,
    select: setActiveCallId,
    close,
    closeAll,
    reload,
    setDisplayMode,
    toComposer,
  };
}
