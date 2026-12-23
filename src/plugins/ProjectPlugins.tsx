// The plugins in the page of a project, and the screens of one of them,
// which take the place of the page.

import { useMemo, useState } from "react";
import { IconPlus } from "../icons";
import type { Project } from "../projects/store";
import { AddPlugin } from "./AddPlugin";
import { PluginScreen, type PluginRoute, type UseSkill } from "./PluginScreen";
import { ProjectRows } from "./ProjectRows";
import { usePluginStrings } from "./strings";
import { projectOf, usable, workingIn, type PluginView } from "./types";
import { useOnScreen } from "./useOnScreen";
import { usePlugins } from "./usePlugins";

/** The screen `route`, opened from the page of `project`. */
export function ProjectPluginScreen({
  route,
  project,
  projects,
  onRoute,
  onUse,
  onDone,
}: {
  route: PluginRoute;
  project: Project;
  projects: readonly Project[];
  onRoute: (route: PluginRoute) => void;
  onUse: UseSkill;
  onDone: (created?: PluginView) => void;
}) {
  const { value: installed } = usePlugins(projects);
  return (
    <PluginScreen
      route={route}
      plugins={installed ? usable(installed) : []}
      projects={projects}
      back={project.title}
      onRoute={onRoute}
      onUse={onUse}
      onDone={onDone}
    />
  );
}

export function ProjectPlugins({
  project,
  projects,
  created,
  onRoute,
  onOpenAll,
}: {
  project: Project;
  projects: readonly Project[];
  /** The plugin that was just created from here. */
  created: PluginView | null;
  onRoute: (route: PluginRoute) => void;
  /** Go to the Plugins screen. */
  onOpenAll?: () => void;
}) {
  const p = usePluginStrings();
  const s = p.project;
  useOnScreen(project);
  const [adding, setAdding] = useState(false);
  const { value: installed, failed, refresh } = usePlugins(useMemo(() => [project], [project]));
  const listed = installed?.projects.find((one) => one.project === project.id);
  const working = installed ? workingIn(installed.plugins, listed?.plugins ?? []).length : 0;
  return (
    <section className="plugin-section" aria-label={s.title}>
      <div className="plugin-head">
        <h2>{s.title}</h2>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          disabled={!project.folderGrantId}
          onClick={() => setAdding(true)}
        >
          <IconPlus size={14} />
          {s.add}
        </button>
      </div>
      {!project.folderGrantId && <p>{p.destination.noFolder}</p>}
      {adding && <AddPlugin project={project.id} onRoute={onRoute} onClose={() => setAdding(false)} />}
      {created && (
        <p className="skills-notice" role="status">
          {p.created(created.name, projectOf(created, projects))}
        </p>
      )}
      {failed && (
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
      )}
      {!installed && !failed && <p role="status">{p.loading}</p>}
      {listed && <ProjectRows label={s.title} listed={listed} refresh={refresh} onRoute={onRoute} />}
      {working > 0 && (
        <button type="button" className="plugin-everywhere" onClick={onOpenAll}>
          {s.everywhere(working)}
        </button>
      )}
    </section>
  );
}
