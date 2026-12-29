// The plugins in the page of a project, and the screens of one of them,
// which take the place of the page.

import { useState, type Dispatch, type SetStateAction } from "react";
import { IconArrowLeft } from "../icons";
import type { Project } from "../projects/store";
import { AddPlugin } from "./AddPlugin";
import { PluginScreen, type PluginRoute, type UseSkill } from "./PluginScreen";
import { ProjectRows } from "./ProjectRows";
import { usePluginStrings } from "./strings";
import { projectOf, usable, workingIn, type PluginView } from "./types";
import { AvailableList } from "./AvailableList";
import { Tabs } from "./Tabs";
import { useProjectStrings } from "../projects/strings";
import { setPluginEnabled } from "./api";
import { keyOf, ownerOf } from "./types";
import { usePlugins } from "./usePlugins";

/** The screen `route`, opened from the page of `project`. */
export function ProjectPluginScreen({
  route,
  projects,
  onRoute,
  onUse,
  onDone,
}: {
  route: PluginRoute;
  projects: readonly Project[];
  onRoute: (route: PluginRoute) => void;
  onUse: UseSkill;
  onDone: (created?: PluginView) => void;
}) {
  const { value: installed } = usePlugins(projects);
  const p = usePluginStrings();
  return (
    <PluginScreen
      route={route}
      plugins={installed ? usable(installed) : []}
      projects={projects}
      back={p.project.back}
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
  const [tab, pick] = useState<"available" | "installed">(created || Object.keys(pending).length ? "installed" : "available");
  const { value: installed, failed, refresh } = library;
  const listed = installed?.projects.find((one) => one.project === project.id);
  const working = installed ? workingIn(installed.plugins, listed?.plugins ?? []).length : 0;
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
    <section className="plugins" aria-label={s.title} inert={busy} aria-busy={busy}>
      <div className="plugins-body">
        <div className="plugin-head">
          <button className="btn btn-ghost btn-sm" onClick={close}><IconArrowLeft size={15} />{s.back}</button>
          <AddPlugin project={project} onRoute={onRoute} />
        </div>
        {!project.folderGrantId && <p>{p.destination.noFolder}</p>}
        {created && (
          <p className="skills-notice" role="status">
            {p.created(created.name, projectOf(created, projects))}
          </p>
        )}
        {project.folderGrantId && <Tabs label={s.title} active={tab} onPick={pick}
          tabs={[{ key: "available", text: p.tabs.available }, { key: "installed", text: p.tabs.installed }]}>
          {tab === "available" ? <AvailableList plugins={installed ? usable(installed) : []} projects={projects}
            project={project.id} onRoute={onRoute} /> : <div className="plugin-section">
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
          </div>}
        </Tabs>}
      </div>
    </section>
  );
}
