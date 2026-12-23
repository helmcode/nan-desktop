// The installed plugins: those of the whole app, then those of each project
// that has any.

import type { Project } from "../projects/store";
import type { TeamProps } from "../skills/SkillsView";
import type { PluginRoute } from "./PluginScreen";
import { PluginRows } from "./PluginRows";
import { ProjectRows } from "./ProjectRows";
import { usePluginStrings } from "./strings";
import type { InUse } from "./teamAdapter";
import { TeamRows } from "./TeamRows";
import { TeamWording } from "./teamWording";
import { hasPlugins, type Installed } from "./types";

export function InstalledList({
  installed,
  projects,
  team,
  refresh,
  onRoute,
  onOpenProject,
}: {
  installed: Installed;
  projects: readonly Project[];
  /** The plugins of the team in use. */
  team: { props: TeamProps; rows: readonly InUse[] } | null;
  refresh: () => Promise<void>;
  onRoute: (route: PluginRoute) => void;
  onOpenProject: (id: string) => void;
}) {
  const p = usePluginStrings();
  /** Those in use in the project, or in the whole app with null. */
  const ofTeam = (project: string | null): InUse[] =>
    (team?.rows ?? []).filter(({ use }) => (project === null ? !use.projects : use.projects?.includes(project)));
  const teamRows = (rows: readonly InUse[]) =>
    team && (
      <TeamWording>
        <TeamRows team={team.props} rows={rows} onRoute={onRoute} />
      </TeamWording>
    );
  const everywhere = ofTeam(null);
  const { plugins, unreadable, failed } = installed;
  return (
    <>
      {plugins.length + unreadable.length + failed.length + everywhere.length > 0 && (
        <section className="plugin-section" aria-label={p.everywhere}>
          <h2>{p.everywhere}</h2>
          <PluginRows
            label={p.everywhere}
            plugins={plugins}
            damaged={unreadable.map(({ id, dir, reason }) => ({ owner: { scope: "app", id }, dir, reason }))}
            failed={failed}
            refresh={refresh}
            onRoute={onRoute}
          />
          {teamRows(everywhere)}
        </section>
      )}
      {projects.map(({ id, title }) => {
        const listed = installed.projects.find((one) => one.project === id && hasPlugins(one));
        const rows = ofTeam(id);
        if (!listed && rows.length === 0) return null;
        return (
          <section key={id} className="plugin-section" aria-label={title}>
            <div className="plugin-head">
              <h2>{title}</h2>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                aria-label={p.project.openOne(title)}
                onClick={() => onOpenProject(id)}
              >
                {p.project.open}
              </button>
            </div>
            {listed && <ProjectRows label={title} listed={listed} refresh={refresh} onRoute={onRoute} />}
            {teamRows(rows)}
          </section>
        );
      })}
    </>
  );
}
