// The MCP App views of the conversation, in the preview's place: a tab per
// view, reload, full screen (Escape leaves it), close, and each view's frame. Every open view
// stays mounted (hidden when it is not the active tab) so switching tabs
// keeps its state. Each view has its own error boundary, so a view that
// crashes the renderer shows Reload while the other tabs keep working.

import { useEscape } from "../../escapeLayers";
import { useT } from "../../i18n";
import { ErrorBoundary } from "../../components/ErrorBoundary";
import { IconExpand, IconMinus, IconReload, IconX } from "../../icons";
import { McpAppFrame } from "./McpAppFrame";
import { Stopped } from "./Stopped";
import type { McpApps, ShownTab } from "./useMcpApps";
import "./apps.css";

export function McpAppPanel({ apps }: { apps: McpApps }) {
  const t = useT();
  const s = t.connectors.apps;
  const active = apps.active;
  const fullscreen = active?.displayMode === "fullscreen";
  useEscape(fullscreen, (e) => {
    e.preventDefault();
    if (active) apps.setDisplayMode(active.card.callId, "inline");
  });
  return (
    <aside className={`preview-pane mcp-app-panel${fullscreen ? " mcp-app-fullscreen" : ""}`} aria-label={s.region}>
      <div className="preview-head">
        <header className="preview-header">
          {/* On Windows and Linux a narrow pane puts these groups on two rows:
              the tabs beside the window buttons, every action below, so the
              panel close is never out of sight. */}
          <div className="preview-head-main">
            <div className="preview-title mcp-app-tabs" role="tablist" aria-label={s.tabs}>
              {apps.tabs.map((tab) => (
                <span key={tab.card.callId} className="mcp-app-tab">
                  <button
                    type="button"
                    role="tab"
                    className="mcp-app-tab-name"
                    aria-selected={tab.card.callId === active?.card.callId}
                    onClick={() => apps.select(tab.card.callId)}
                  >
                    {tab.title}
                  </button>
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={s.close(tab.title)}
                    title={s.close(tab.title)}
                    onClick={() => apps.close(tab.card.callId)}
                  >
                    <IconX size={14} />
                  </button>
                </span>
              ))}
            </div>
          </div>
          {active && (
            <div className="preview-head-tools">
              <button
                type="button"
                className="icon-btn"
                aria-label={s.reloadView(active.title)}
                title={s.reloadView(active.title)}
                onClick={() => apps.reload(active.card.callId)}
              >
                <IconReload size={16} />
              </button>
              <button
                type="button"
                className="icon-btn"
                aria-label={fullscreen ? s.exitFullscreen : s.fullscreen}
                title={fullscreen ? s.exitFullscreen : s.fullscreen}
                onClick={() => apps.setDisplayMode(active.card.callId, fullscreen ? "inline" : "fullscreen")}
              >
                {fullscreen ? <IconMinus size={16} /> : <IconExpand size={16} />}
              </button>
            </div>
          )}
          <div className="preview-end-actions">
            <button
              type="button"
              className="icon-btn"
              aria-label={s.closePanel}
              title={s.closePanel}
              onClick={apps.closeAll}
            >
              <IconX size={16} />
            </button>
          </div>
        </header>
      </div>
      {active?.restored && active.url && !active.partial && (
        <p className="preview-note mcp-app-partial" role="status">{s.restored}</p>
      )}
      {active?.partial && <p className="preview-note mcp-app-partial">{s.partial}</p>}
      <div className="mcp-app-body">
        {apps.tabs.map((tab) => (
          <ErrorBoundary
            key={tab.card.callId}
            resetKey={`${tab.card.callId}-${tab.version}`}
            fallback={<Stopped hidden={tab.card.callId !== active?.card.callId} text={s.crashed} onReload={() => apps.reload(tab.card.callId)} />}
          >
            <TabBody tab={tab} active={tab.card.callId === active?.card.callId} apps={apps} />
          </ErrorBoundary>
        ))}
      </div>
    </aside>
  );
}

function TabBody({ tab, active, apps }: { tab: ShownTab; active: boolean; apps: McpApps }) {
  const s = useT().connectors.apps;
  if (tab.error) {
    return <Stopped hidden={!active} text={s.failed} onReload={() => apps.reload(tab.card.callId)} />;
  }
  if (!tab.url) {
    return (
      <p className="preview-note mcp-app-state" hidden={!active} aria-busy="true">
        {s.loading}
      </p>
    );
  }
  return (
    <McpAppFrame
      key={`${tab.card.callId}-${tab.version}`}
      tab={tab}
      url={tab.url}
      active={active}
      onDisplayMode={(mode) => apps.setDisplayMode(tab.card.callId, mode)}
      onMessage={apps.toComposer}
      onReload={() => apps.reload(tab.card.callId)}
    />
  );
}
