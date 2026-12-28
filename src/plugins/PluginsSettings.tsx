// The Plugins section of Settings: how many there are, and the way to them.

import { useProjectLibrary } from "../projects/ProjectProvider";
import { usePluginStrings } from "./strings";
import { usable } from "./types";
import { usePlugins } from "./usePlugins";

export function PluginsSettings({ onBack, onOpen }: { onBack: () => void; onOpen: () => void }) {
  const p = usePluginStrings();
  const s = p.settings;
  const { value: installed, failed } = usePlugins(useProjectLibrary()?.projects ?? []);
  const app = installed?.plugins.length ?? 0;
  const inProjects = installed ? usable(installed).length - app : 0;
  return (
    <section className="settings" aria-labelledby="plugins-settings-title">
      <header className="settings-header">
        <button type="button" className="btn btn-ghost btn-sm" onClick={onBack}>
          {p.back}
        </button>
        <h1 id="plugins-settings-title">{p.title}</h1>
      </header>
      <div className="settings-body plugin-choices">
        {failed && !installed && (
          <p className="inline-error" role="alert">
            {p.loadFailed}
          </p>
        )}
        {!failed && !installed && <p role="status">{p.loading}</p>}
        {installed && (
          <div>
            <strong>{s.installed(app + inProjects)}</strong>
            {inProjects > 0 && <p className="skill-hint">{s.where(app, inProjects)}</p>}
          </div>
        )}
        <div>
          <button type="button" className="btn btn-primary" onClick={onOpen}>
            {s.open}
          </button>
        </div>
      </div>
    </section>
  );
}
