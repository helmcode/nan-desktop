// The installed plugins: those of the whole app, then those of each project
// that has any.

import type { Project } from "../projects/store";
import type { PluginRoute } from "./PluginScreen";
import { PluginRows } from "./PluginRows";
import { ProjectRows } from "./ProjectRows";
import { usePluginStrings } from "./strings";
import { hasPlugins, type Installed } from "./types";

export function InstalledList({
  installed,
  projects,
  refresh,
  onRoute,
  onOpenProject,
}: {
  installed: Installed;
  projects: readonly Project[];
  refresh: () => Promise<void>;
  onRoute: (route: PluginRoute) => void;
  onOpenProject: (id: string) => void;
}) {
  const p = usePluginStrings();
  return (
    <>
      {installed.plugins.length + installed.unreadable.length > 0 && (
        <section className="plugin-section" aria-label={p.everywhere}>
          <h2>{p.everywhere}</h2>
          <PluginRows
            label={p.everywhere}
            plugins={installed.plugins}
            damaged={installed.unreadable.map(({ id, dir, reason }) => ({ owner: { scope: "app", id }, dir, reason }))}
            refresh={refresh}
            onRoute={onRoute}
          />
        </section>
      )}
      {installed.projects.filter(hasPlugins).map((listed) => {
        const title = projects.find((project) => project.id === listed.project)?.title ?? "";
        return (
          <section key={listed.project} className="plugin-section" aria-label={title}>
            <div className="plugin-head">
              <h2>{title}</h2>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                aria-label={p.project.openOne(title)}
                onClick={() => onOpenProject(listed.project)}
              >
                {p.project.open}
              </button>
            </div>
            <ProjectRows label={title} listed={listed} refresh={refresh} onRoute={onRoute} />
          </section>
        );
      })}
    </>
  );
}
