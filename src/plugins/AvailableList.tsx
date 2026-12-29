// The plugins that can be installed. One that is already in the whole app
// can still go in a project.

import { useState } from "react";
import type { Project } from "../projects/store";
import { availableFrom, type AvailablePlugin } from "./available";
import type { Target } from "./Destination";
import { InstallDialog } from "./InstallDialog";
import type { PluginRoute } from "./PluginScreen";
import { ServiceList } from "./ServiceList";
import { usePluginStrings } from "./strings";
import { ownerOf, uses, type PluginView } from "./types";

export function AvailableList({
  plugins,
  projects,
  project,
  onRoute,
}: {
  /** The installed ones. */
  plugins: readonly PluginView[];
  projects: readonly Project[];
  /** The project it was opened from, if any. */
  project: string | null;
  onRoute: (route: PluginRoute) => void;
}) {
  const a = usePluginStrings().available;
  const [installing, setInstalling] = useState<{ plugin: AvailablePlugin; target: Target } | null>(null);
  const inApp = plugins.filter((plugin) => plugin.scope === "app");
  const other = project ?? projects.find((one) => one.folderGrantId)?.id;
  return (
    <>
      <ServiceList labels={a.list}>
        {(entry) => {
          if (project && plugins.some(plugin => plugin.scope === "project" && plugin.project === project && uses(plugin, entry.url))) {
            return <span className="plugin-badge">{a.installed}</span>;
          }
          const installed = !project && inApp.some((plugin) => uses(plugin, entry.url));
          const toProject = project !== null || installed;
          const target: Target = toProject && other ? { kind: "project", project: other } : { kind: "app" };
          return (
            <div className="plugin-actions">
              {installed && <span className="plugin-badge">{a.installed}</span>}
              {(!installed || other) && (
                <button
                  type="button"
                  className={`btn btn-sm ${installed ? "btn-ghost" : "btn-secondary"}`}
                  aria-label={installed ? a.installOneInProject(entry.name) : a.installOne(entry.name)}
                  onClick={() => setInstalling({ plugin: availableFrom(entry), target })}
                >
                  {installed ? a.installInProject : a.install}
                </button>
              )}
            </div>
          );
        }}
      </ServiceList>
      {installing && (
        <InstallDialog
          plugin={installing.plugin}
          initial={installing.target}
          project={project}
          projects={projects}
          onInstalled={(plugin, authorize) => onRoute({ kind: "detail", owner: ownerOf(plugin), authorize })}
          onClose={() => setInstalling(null)}
        />
      )}
    </>
  );
}
