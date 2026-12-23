// The screen of one plugin: creating it, importing it, installing it, its
// detail or its review. It opens from the Plugins screen and from the page of
// a project, and goes back to where it was opened.

import { useContext } from "react";
import "../connectors/connectors.css";
import "../skills/skills.css";
import type { Project } from "../projects/store";
import type { TeamProps } from "../skills/SkillsView";
import { AvailableList } from "./AvailableList";
import { CreatePlugin } from "./CreatePlugin";
import { ImportPlugin } from "./ImportPlugin";
import { LeaveGuardContext } from "./leaveGuard";
import { PluginDetail } from "./PluginDetail";
import "./plugins.css";
import { ReviewPlugin } from "./ReviewPlugin";
import { usePluginStrings } from "./strings";
import { useOnScreen } from "./useOnScreen";
import { TeamDetail } from "./TeamDetail";
import { TeamWording } from "./teamWording";
import { keyOf, ownerOf, type Owner, type PluginView, type Seed } from "./types";

/** Use a skill, by its id, in a new chat of the project or outside them. */
export type UseInChat = (skill: string, project: Project | null) => void;

/** Use the skill `id` of the plugin in a new chat. */
export type UseSkill = (plugin: PluginView, id: string) => void;

export type PluginRoute =
  | { kind: "create"; project: string | null; seed?: Seed }
  | { kind: "import"; project: string | null }
  /** What can be installed in `project`. */
  | { kind: "available"; project: string }
  | { kind: "detail"; owner: Owner; authorize: string | null }
  | { kind: "review"; project: string; dir: string }
  /** One of the team's library. */
  | { kind: "team"; id: string };

export function PluginScreen({
  route,
  plugins,
  projects,
  team = null,
  back,
  onRoute,
  onUse,
  onDone,
}: {
  route: PluginRoute;
  /** The plugins in use, to tell when an address is repeated. */
  plugins: readonly PluginView[];
  projects: readonly Project[];
  /** The team's library, if the user has one here. */
  team?: TeamProps | null;
  /** Where it goes back to. */
  back: string;
  onRoute: (route: PluginRoute) => void;
  onUse: UseSkill;
  /** Go back, with the plugin that was created, if any. */
  onDone: (created?: PluginView) => void;
}) {
  const p = usePluginStrings();
  const guard = useContext(LeaveGuardContext);
  const leave = (): void => onDone();
  const owner = route.kind === "detail" ? route.owner : null;
  const project = owner?.scope === "project" ? owner.project : null;
  useOnScreen(projects.find(({ id }) => id === project) ?? null);
  return (
    <section className="plugins">
      <div className="plugins-body">
        <div>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => guard.leave(leave)}>
            {back}
          </button>
        </div>
        {route.kind === "create" && (
          <CreatePlugin
            plugins={plugins}
            projects={projects}
            project={route.project}
            seed={route.seed ?? null}
            onCancel={leave}
            onCreated={onDone}
          />
        )}
        {route.kind === "import" && (
          <ImportPlugin
            plugins={plugins}
            projects={projects}
            project={route.project}
            onCancel={leave}
            onImported={onDone}
          />
        )}
        {route.kind === "available" && (
          <>
            <h1>{p.tabs.available}</h1>
            <AvailableList plugins={plugins} projects={projects} project={route.project} onRoute={onRoute} />
          </>
        )}
        {route.kind === "detail" && (
          <PluginDetail
            key={keyOf(route.owner)}
            owner={route.owner}
            plugins={plugins}
            projects={projects}
            team={team}
            authorize={route.authorize}
            onUse={onUse}
            onReview={(project, dir) => onRoute({ kind: "review", project, dir })}
            onCopied={(copy) => onRoute({ kind: "detail", owner: ownerOf(copy), authorize: null })}
            onDeleted={leave}
          />
        )}
        {route.kind === "team" && team && (
          <TeamWording>
            <TeamDetail
              key={route.id}
              id={route.id}
              team={team}
              plugins={plugins}
              projects={projects}
              onRoute={onRoute}
            />
          </TeamWording>
        )}
        {route.kind === "review" && (
          <ReviewPlugin
            project={route.project}
            dir={route.dir}
            onNotNow={leave}
            onApproved={(plugin) => onRoute({ kind: "detail", owner: ownerOf(plugin), authorize: null })}
          />
        )}
      </div>
    </section>
  );
}
