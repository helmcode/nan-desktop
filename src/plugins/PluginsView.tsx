// The Plugins screen: every installed plugin, those that can be installed,
// one of them, or creating one.

import { useRef, useState } from "react";
import "../connectors/connectors.css";
import "../skills/skills.css";
import { useProjectLibrary } from "../projects/ProjectProvider";
import type { Project } from "../projects/store";
import type { TeamProps } from "../skills/teamText";
import { AvailableList } from "./AvailableList";
import { InstalledList } from "./InstalledList";
import { PluginScreen, type PluginRoute, type UseInChat } from "./PluginScreen";
import "./plugins.css";
import { usePluginStrings } from "./strings";
import { Tabs } from "./Tabs";
import { inUse } from "./teamAdapter";
import { TeamList } from "./TeamList";
import { TeamWording } from "./teamWording";
import { hasPlugins, projectOf, usable, type PluginView } from "./types";
import { useMigratedNotice } from "./useMigratedNotice";
import { usePlugins } from "./usePlugins";

const NO_PROJECTS: readonly Project[] = [];

export function PluginsView({
  initial = null,
  team = null,
  onUse,
  onTextUsed,
  onClose,
  onOpenProject,
}: {
  /** The screen to start on; without it, the list. */
  initial?: PluginRoute | null;
  /** The team's library; without it there is no Team tab. */
  team?: TeamProps | null;
  onUse: UseInChat;
  /** A plugin was created with the text of a chat. */
  onTextUsed: () => void;
  onClose: () => void;
  onOpenProject: (id: string) => void;
}) {
  const p = usePluginStrings();
  const projects = useProjectLibrary()?.projects ?? NO_PROJECTS;
  const { value: installed, failed, refresh } = usePlugins(projects);
  const returnTo = useRef<"header" | "empty" | null>(null);
  const [route, setRoute] = useState(initial);
  const [tab, setTab] = useState<"installed" | "available" | "team">("installed");
  const [created, setCreated] = useState<PluginView | null>(null);
  const migrated = useMigratedNotice(route === null && !!installed?.migrated);

  if (route) {
    return (
      <PluginScreen
        route={route}
        plugins={installed ? usable(installed) : []}
        projects={projects}
        team={team}
        back={p.back}
        onRoute={setRoute}
        onUse={(plugin, skill) => onUse(skill, projects.find(({ id }) => plugin.scope === "project" && id === plugin.project) ?? null)}
        onDone={(plugin) => {
          if (plugin && route.kind === "create" && route.seed?.kind === "text") onTextUsed();
          if (plugin && returnTo.current === "empty") returnTo.current = "header";
          setRoute(null);
          setCreated(plugin ?? null);
          void refresh();
        }}
      />
    );
  }

  const add = (source: "header" | "empty") => (
    <>
      <button type="button" className="btn btn-secondary" onClick={() => setRoute({ kind: "import", project: null })}>
        {p.import.action}
      </button>
      <button
        type="button"
        className="btn btn-primary"
        ref={(node) => {
          if (node && returnTo.current === source) {
            returnTo.current = null;
            node.focus();
          }
        }}
        onClick={() => {
          returnTo.current = source;
          setRoute({ kind: "create", project: null });
        }}
      >
        {p.create}
      </button>
    </>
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
    if (!installed) return <p role="status">{p.loading}</p>;
    const fromTeam = team ? inUse(team.state.view, installed.plugins) : [];
    const none = installed.plugins.length + installed.unreadable.length + installed.failed.length + fromTeam.length === 0;
    if (none && !installed.projects.some(hasPlugins)) {
      return (
        <div className="plugin-empty">
          <h2>{p.empty}</h2>
          <p>{p.emptyHint}</p>
          <div className="plugin-actions">
            <button type="button" className="btn btn-secondary" onClick={() => setTab("available")}>
              {p.available.see}
            </button>
            {add("empty")}
          </div>
        </div>
      );
    }
    return (
      <InstalledList
        installed={installed}
        projects={projects}
        team={team && { props: team, rows: fromTeam }}
        refresh={refresh}
        onRoute={setRoute}
        onOpenProject={onOpenProject}
      />
    );
  };

  return (
    <section className="plugins">
      <div className="plugins-body">
        <div>
          <button type="button" className="btn btn-ghost btn-sm" onClick={onClose}>
            {p.back}
          </button>
        </div>
        <div className="plugin-head">
          <h1>{p.title}</h1>
          <div className="plugin-actions">{add("header")}</div>
        </div>
        {migrated && (
          <p className="skills-notice" role="status">
            {p.migrated}
          </p>
        )}
        {created && (
          <p className="skills-notice" role="status">
            {p.created(created.name, projectOf(created, projects))}
          </p>
        )}
        <Tabs
          label={p.title}
          tabs={[
            { key: "installed", text: p.tabs.installed },
            { key: "available", text: p.tabs.available },
            ...(team ? [{ key: "team" as const, text: p.team.title }] : []),
          ]}
          active={tab}
          onPick={setTab}
        >
          {tab === "team" && team ? (
            <TeamWording>
              <TeamList team={team} plugins={installed?.plugins ?? []} projects={projects} onRoute={setRoute} />
            </TeamWording>
          ) : tab !== "available" ? (
            list()
          ) : (
            <AvailableList
              plugins={installed?.plugins ?? []}
              projects={projects}
              project={null}
              onRoute={(next) => {
                setTab("installed");
                setRoute(next);
              }}
            />
          )}
        </Tabs>
      </div>
    </section>
  );
}
