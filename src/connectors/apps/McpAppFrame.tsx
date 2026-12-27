// One view's frame: its sandboxed page (the same scheme, sandbox and
// referrer policy as the site preview) and its bridge. When the bridge
// stops, the tab shows why and a Reload button instead.

import { useRef } from "react";
import { useI18n } from "../../i18n";
import { SITE_SANDBOX } from "../../preview/sitePreview";
import type { DisplayMode } from "./bridge";
import { Stopped } from "./Stopped";
import { useMcpAppBridge } from "./useMcpAppBridge";
import type { AppTab } from "./useMcpApps";

export function McpAppFrame({
  tab,
  url,
  active,
  onDisplayMode,
  onMessage,
  onReload,
}: {
  tab: AppTab;
  url: string;
  active: boolean;
  onDisplayMode: (mode: DisplayMode) => void;
  onMessage: (text: string) => void;
  onReload: () => void;
}) {
  const { locale, t } = useI18n();
  const s = t.connectors.apps;
  const frame = useRef<HTMLIFrameElement>(null);
  const bridge = useMcpAppBridge({ frame, tab, active, locale, onDisplayMode, onMessage });
  if (bridge.failure) {
    const text = bridge.failure === "navigated" ? s.navigated : s.noStart;
    return <Stopped hidden={!active} text={text} onReload={onReload} />;
  }
  return (
    <iframe
      ref={frame}
      className="preview-site-frame mcp-app-frame"
      src={url}
      sandbox={SITE_SANDBOX}
      referrerPolicy="no-referrer"
      title={s.frameTitle(tab.card.tool, tab.card.connector)}
      hidden={!active}
      style={bridge.height !== null && tab.displayMode === "inline" ? { minHeight: bridge.height } : undefined}
      onLoad={bridge.onLoad}
    />
  );
}
