// The plugins in the page of a project, and the screens of one of them,
// which take the place of the page.

import { useState, type Dispatch, type SetStateAction } from "react";
import { IconPlus } from "../icons";
import type { Project } from "../projects/store";
import { AddPlugin } from "./AddPlugin";
import { PluginScreen, type PluginRoute, type UseSkill } from "./PluginScreen";
import { ProjectRows } from "./ProjectRows";
import { usePluginStrings } from "./strings";
import { projectOf, usable, workingIn, type PluginView } from "./types";
import { ProjectDialog } from "../projects/ProjectDialog";
import { useProjectStrings } from "../projects/strings";
import { setPluginEnabled } from "./api";
import { keyOf, ownerOf } from "./types";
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
  close,
  library,
  pending,
  set,
  onRoute,
  onOpenAll,
}: {
  project: Project;
  projects: readonly Project[];
  /** The plugin that was just created from here. */
  created: PluginView | null;
  pending: Record<string, boolean>;
  set: Dispatch<SetStateAction<Record<string, boolean>>>;
  library: ReturnType<typeof usePlugins>;
  close: () => void;
  onRoute: (route: PluginRoute) => void;
  /** Go to the Plugins screen. */
  onOpenAll?: () => void;
}) {
  const p = usePluginStrings();
  const s = p.project;
  const strings = useProjectStrings();
  const [busy, setBusy] = useState(false);
  const [error, fail] = useState(false);
  const [adding, setAdding] = useState(false);
  const { value: installed, failed, refresh } = library;
  const listed = installed?.projects.find((one) => one.project === project.id);
  const working = installed ? workingIn(installed.plugins, listed?.plugins ?? []).length : 0;
  if (adding) return <AddPlugin project={project.id} onRoute={onRoute} onClose={() => setAdding(false)} />;
  const save = async () => {
    if (!listed || busy) return;
    setBusy(true);
    fail(false);
    const changed: PluginView[] = [];
    try {
      for (const plugin of listed.plugins) {
        const value = pending[keyOf(plugin)];
        if (value === undefined || plugin.enabled === value || plugin.approval !== "approved") continue;
        await setPluginEnabled(ownerOf(plugin), value);
        changed.push(plugin);
      }
      await refresh();
      close();
    } catch {
      for (const plugin of changed) await setPluginEnabled(ownerOf(plugin), plugin.enabled).catch(() => {});
      await refresh();
      fail(true);
    } finally { setBusy(false); }
  };
  return (
    <ProjectDialog title={s.title} close={close} busy={busy}>
    <section className="plugin-section" aria-label={s.title}>
      <div className="plugin-head">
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
      {listed && <ProjectRows label={s.title} listed={{ ...listed,
        plugins: listed.plugins.map(plugin => ({ ...plugin, enabled: pending[keyOf(plugin)] ?? plugin.enabled })) }}
        stage={(plugin, enabled) => set(prev => ({ ...prev, [keyOf(plugin)]: enabled }))}
        refresh={refresh} onRoute={onRoute} />}
      {working > 0 && (
        <button type="button" className="plugin-everywhere" onClick={onOpenAll}>
          {s.everywhere(working)}
        </button>
      )}
      {error && <p role="alert">{strings.pluginError}</p>}
      <div className="modal-actions">
        <button className="btn btn-secondary" onClick={close}>{strings.cancel}</button>
        <button className="btn btn-primary" disabled={!listed || !!listed.error || failed} onClick={save}>{strings.save}</button>
      </div>
    </section>
    </ProjectDialog>
  );
}
