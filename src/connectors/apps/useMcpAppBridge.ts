// The host end of one view's bridge. Only messages whose source is the
// view's own frame window are read; the frame is sandboxed without
// allow-same-origin, so its origin is opaque and never trusted, and
// replies go to that window alone. The view starts when it sends
// `ui/notifications/initialized` after `ui/initialize`; it then gets the
// call's arguments and result. A view that does not start within
// START_TIMEOUT_MS shows an error with Reload. A second load of the frame,
// or a second `ui/initialize` after the view started, means another
// document is in the frame: the bridge stops and the tab shows an error
// with Reload. Only the active tab may change its display mode, write to
// the composer or ask to open a link; one link waits for confirmation at
// a time and at most MAX_PENDING_CALLS tool calls run at once.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { Theme } from "../../theme/theme";
import { callAppTool, openAppLink } from "./api";
import {
  REFUSED,
  failure,
  initializeResult,
  notification,
  result,
  route,
  type AppAction,
  type DisplayMode,
  type JsonObject,
} from "./bridge";
import type { AppTab } from "./useMcpApps";

/** How long a view may take to start after its page loads. */
export const START_TIMEOUT_MS = 10_000;
/** Tallest height a view may ask for, in pixels. */
const MAX_HEIGHT = 4000;
/** Most tool calls of one view running at once. */
export const MAX_PENDING_CALLS = 4;

const INTERNAL_ERROR = -32603;

type BridgeFailure = "no_start" | "navigated";

interface BridgeOptions {
  frame: RefObject<HTMLIFrameElement | null>;
  tab: AppTab;
  /** The tab is the one the panel shows. */
  active: boolean;
  locale: string;
  onDisplayMode: (mode: DisplayMode) => void;
  onMessage: (text: string) => void;
}

interface Bridge {
  /** The height the view asked for, if any. */
  height: number | null;
  failure: BridgeFailure | null;
  onLoad: () => void;
}

function currentTheme(): Theme {
  return document.documentElement.dataset.theme === "light" ? "light" : "dark";
}

/** The app's theme, following changes of `data-theme` on <html>. */
function useDocumentTheme(): Theme {
  const [theme, setTheme] = useState<Theme>(currentTheme);
  useEffect(() => {
    const observer = new MutationObserver(() => setTheme(currentTheme()));
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => observer.disconnect();
  }, []);
  return theme;
}

export function useMcpAppBridge(options: BridgeOptions): Bridge {
  const { frame, tab, locale } = options;
  const { displayMode } = tab;
  const theme = useDocumentTheme();
  const [height, setHeight] = useState<number | null>(null);
  const [failed, setFailed] = useState<BridgeFailure | null>(null);
  const [loaded, setLoaded] = useState(false);
  const loads = useRef(0);
  const started = useRef(false);
  const stopped = useRef(false);
  const linkWaiting = useRef(false);
  const pendingCalls = useRef(0);
  const latest = useRef(options);
  const themeRef = useRef(theme);

  useLayoutEffect(() => {
    latest.current = options;
    themeRef.current = theme;
  });

  const post = useCallback(
    (message: JsonObject): void => {
      if (stopped.current) return;
      frame.current?.contentWindow?.postMessage(message, "*");
    },
    [frame],
  );

  const stop = useCallback((): void => {
    stopped.current = true;
    setFailed("navigated");
  }, []);

  const handle = useCallback(
    (action: AppAction): void => {
      const { tab: current, active, locale: lang, onDisplayMode, onMessage } = latest.current;
      const target = {
        conversationId: current.card.conversationId,
        connectorId: current.card.connectorId,
        tool: current.card.tool,
      };
      const refuse = (id: string | number, message: string): void => post(failure(id, REFUSED, message));
      switch (action.type) {
        case "initialize":
          if (started.current) {
            stop();
            return;
          }
          post(
            result(
              action.id,
              initializeResult({
                theme: themeRef.current,
                locale: lang,
                displayMode: current.displayMode,
                tool: current.tool,
              }),
            ),
          );
          return;
        case "initialized":
          if (started.current) return;
          started.current = true;
          post(notification("ui/notifications/tool-input", { arguments: current.input }));
          post(notification("ui/notifications/tool-result", current.result));
          return;
        case "call":
          if (pendingCalls.current >= MAX_PENDING_CALLS) {
            refuse(action.id, "Too many tool calls in progress.");
            return;
          }
          pendingCalls.current += 1;
          callAppTool(target, action.name, action.arguments)
            .then((answer) => post(result(action.id, answer)))
            .catch(() => post(failure(action.id, INTERNAL_ERROR, "The tool call failed.")))
            .finally(() => {
              pendingCalls.current -= 1;
            });
          return;
        case "message":
          if (!active) {
            refuse(action.id, "The view is not the active tab.");
            return;
          }
          onMessage(action.text);
          post(result(action.id, {}));
          return;
        case "open-link":
          if (!active) {
            refuse(action.id, "The view is not the active tab.");
            return;
          }
          if (linkWaiting.current) {
            refuse(action.id, "A link is already waiting for confirmation.");
            return;
          }
          linkWaiting.current = true;
          openAppLink(target.connectorId, action.url)
            .then((opened) => post(result(action.id, opened ? {} : { isError: true })))
            .catch(() => post(result(action.id, { isError: true })))
            .finally(() => {
              linkWaiting.current = false;
            });
          return;
        case "size":
          setHeight(Math.min(Math.ceil(action.height), MAX_HEIGHT));
          return;
        case "display-mode":
          if (!active) {
            refuse(action.id, "The view is not the active tab.");
            return;
          }
          onDisplayMode(action.mode);
          post(result(action.id, { mode: action.mode }));
          return;
        case "ping":
          post(result(action.id, {}));
          return;
        case "refuse":
          post(failure(action.id, action.code, action.message));
          return;
        case "ignore":
          return;
      }
    },
    [post, stop],
  );

  // The frame can send its only initialize message before passive effects
  // run. Listen as part of the same commit that attaches the frame.
  useLayoutEffect(() => {
    const onWindowMessage = (event: MessageEvent): void => {
      const source = frame.current?.contentWindow;
      if (!source || event.source !== source || stopped.current) return;
      handle(route(event.data));
    };
    window.addEventListener("message", onWindowMessage);
    return () => window.removeEventListener("message", onWindowMessage);
  }, [frame, handle]);

  useEffect(() => {
    if (!loaded) return;
    const timer = window.setTimeout(() => {
      if (!started.current) setFailed("no_start");
    }, START_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [loaded]);

  useLayoutEffect(() => {
    if (started.current) post(notification("ui/notifications/host-context-changed", { displayMode, theme, locale }));
  }, [displayMode, theme, locale, post]);

  const onLoad = useCallback((): void => {
    loads.current += 1;
    if (loads.current > 1) {
      stop();
      return;
    }
    setLoaded(true);
  }, [stop]);

  return { height, failure: failed, onLoad };
}
