// The screen of one plugin: creating it, installing it, its detail or its review. It opens
// from the Plugins screen and from the page of a project, and goes back to
// where it was opened.

import { useContext } from "react";
import "../connectors/connectors.css";
import "../skills/skills.css";
import type { Project } from "../projects/store";
import type { TeamProps } from "../skills/SkillsView";
import { AvailableList } from "./AvailableList";
import { CreatePlugin } from "./CreatePlugin";
import { LeaveGuardContext } from "./leaveGuard";
import { PluginDetail } from "./PluginDetail";
import "./plugins.css";
import { ReviewPlugin } from "./ReviewPlugin";
import { usePluginStrings } from "./strings";
import { TeamDetail } from "./TeamDetail";
import { TeamWording } from "./teamWording";
import { keyOf, ownerOf, type Owner, type PluginView } from "./types";

export type PluginRoute =
  | { kind: "create"; project: string | null }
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
  /** Go back, with the plugin that was created, if any. */
  onDone: (created?: PluginView) => void;
}) {
  const p = usePluginStrings();
  const guard = useContext(LeaveGuardContext);
  const leave = (): void => onDone();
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
            onCancel={leave}
            onCreated={onDone}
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
            onReview={(project, dir) => onRoute({ kind: "review", project, dir })}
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
