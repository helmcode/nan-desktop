// The Plugins screen: the installed plugins, one of them, or creating one.

import { useContext, useState } from "react";
import "../connectors/connectors.css";
import "../skills/skills.css";
import { CreatePlugin } from "./CreatePlugin";
import { InstalledList } from "./InstalledList";
import { LeaveGuardContext } from "./leaveGuard";
import { PluginDetail } from "./PluginDetail";
import "./plugins.css";
import { usePluginStrings } from "./strings";
import { usePlugins } from "./usePlugins";

type Route = { kind: "list"; created?: string } | { kind: "create" } | { kind: "detail"; id: string; authorize: string | null };

export function PluginsView({ onClose }: { onClose: () => void }) {
  const p = usePluginStrings();
  const guard = useContext(LeaveGuardContext);
  const { value: listed, failed, refresh } = usePlugins();
  const [route, setRoute] = useState<Route>({ kind: "list" });
  const plugins = listed?.plugins ?? [];
  const toList = (): void => setRoute({ kind: "list" });
  const create = (
    <button type="button" className="btn btn-primary" onClick={() => setRoute({ kind: "create" })}>
      {p.create}
    </button>
  );

  const list = () => {
    if (failed) {
      return (
        <>
          <p className="inline-error" role="alert">
            {p.loadFailed}
          </p>
          <div className="plugin-actions">
            <button type="button" className="btn btn-secondary" onClick={() => void refresh()}>
              {p.tryAgain}
            </button>
          </div>
        </>
      );
    }
    if (!listed) return <p role="status">{p.loading}</p>;
    if (listed.plugins.length + listed.unreadable.length === 0) {
      return (
        <div className="plugin-empty">
          <h2>{p.empty}</h2>
          <p>{p.emptyHint}</p>
          {create}
        </div>
      );
    }
    return (
      <InstalledList
        listed={listed}
        refresh={refresh}
        onOpen={(id, authorize) => setRoute({ kind: "detail", id, authorize })}
      />
    );
  };

  return (
    <section className="plugins">
      <div className="plugins-body">
        <div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => (route.kind === "list" ? onClose() : guard.leave(toList))}
          >
            {p.back}
          </button>
        </div>
        {route.kind === "create" && (
          <CreatePlugin
            plugins={plugins}
            onCancel={toList}
            onCreated={(plugin) => {
              setRoute({ kind: "list", created: plugin.name });
              void refresh();
            }}
          />
        )}
        {route.kind === "detail" && (
          <PluginDetail key={route.id} id={route.id} plugins={plugins} authorize={route.authorize} onDeleted={toList} />
        )}
        {route.kind === "list" && (
          <>
            <div className="plugin-head">
              <h1>{p.title}</h1>
              {create}
            </div>
            {route.created !== undefined && (
              <p className="skills-notice" role="status">
                {p.created(route.created)}
              </p>
            )}
            {list()}
          </>
        )}
      </div>
    </section>
  );
}
