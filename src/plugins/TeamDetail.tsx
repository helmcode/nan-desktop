// A plugin of the team: what it is, what it has and where the user has it
// in use. Only its author can edit it; anyone can make a copy of their own.

import { useState } from "react";
import { Switch } from "../components/Switch";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { teamProblemText, type TeamProps } from "../skills/teamText";
import type { Skill } from "../skills/skills";
import { isServed, ownTeamSkillForEdit, type LocalBundle, type TeamSkill } from "../skills/team";
import { deletePlugin, listPlugins, shareBundle } from "./api";
import { pluginErrorText } from "./errors";
import type { PluginRoute } from "./PluginScreen";
import { visible } from "./review";
import { usePluginStrings } from "./strings";
import { asSkill, findTeamPlugin, sourceOf, usageOf } from "./teamAdapter";
import { copyToApp } from "./teamCopy";
import { stillUsedText, TeamFacts, TeamProblemNote } from "./TeamParts";
import { withLinkOf } from "./teamState";
import { appIdOf, ownerOf, type PluginView } from "./types";
import { UseTeamPlugin } from "./UseTeamPlugin";
import { stay, useAskToLeave } from "./useAskToLeave";
import { useTeam } from "./useTeam";
import { useTeamSkill } from "./useTeamSkill";

export function TeamDetail({
  id,
  team,
  plugins,
  projects,
  onRoute,
}: {
  id: string;
  team: TeamProps;
  /** The installed plugins, among which its author's own copy may be. */
  plugins: readonly PluginView[];
  projects: readonly Project[];
  onRoute: (route: PluginRoute) => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.team;
  const { profileId, state: { view }, onState } = team;
  const plugin = findTeamPlugin(view, id);
  const { content, retry } = useTeamSkill(profileId, plugin?.meta);
  const actions = useTeam(team, [id]);
  const [copying, setCopying] = useState(false);
  useAskToLeave(copying ? stay : null);
  const [error, setError] = useState<string | null>(null);
  if (!plugin) return <p role="alert">{t.skills.team.unavailable}</p>;

  const { meta } = plugin;
  const source = meta.mine ? sourceOf(view, id, plugins) : null;
  const use = source ? null : usageOf(view, plugin);
  const stillUsed = stillUsedText(p, meta);
  const busy = copying || actions.busy(id);
  const skill = content && "skill" in content ? content.skill : null;

  const run = async (job: () => Promise<PluginView | string>): Promise<void> => {
    setCopying(true);
    setError(null);
    try {
      const done = await job();
      if (typeof done !== "string") return onRoute({ kind: "detail", owner: ownerOf(done), authorize: null });
      setError(done);
    } catch (err) {
      setError(pluginErrorText(t, p, err));
    }
    setCopying(false);
  };

  /** The plugin of the user that updates this one when it is shared again,
   *  made now if there is none. */
  const own = async (): Promise<PluginView | string> => {
    const existing = sourceOf(view, id, (await listPlugins()).plugins);
    if (existing) return existing;
    let copy: PluginView | undefined;
    const create = async (latest: TeamSkill): Promise<Skill> => {
      copy = await copyToApp(latest);
      return asSkill(copy, copy.skills[0]);
    };
    const bundleOf = (name: string): Promise<LocalBundle> =>
      copy ? shareBundle(appIdOf(copy), copy.base, name) : Promise.reject(new Error());
    const done = await ownTeamSkillForEdit(profileId, meta, create, bundleOf);
    if (done.ok && copy) {
      onState((prev) => ({ ...prev, view: withLinkOf(prev.view, done.view, done.skill.id) }));
      return copy;
    }
    // Without the link it would be one more copy each time. What matters is
    // why there is no link, even if the copy stays.
    if (copy) await deletePlugin(ownerOf(copy), null).catch(() => undefined);
    return "problem" in done
      ? teamProblemText(t, done.problem)
      : pluginErrorText(t, p, "error" in done ? done.error : null);
  };

  return (
    <>
      <header className="plugin-head">
        <div className="plugin-text">
          <h1>{plugin.name}</h1>
          {plugin.description && <p>{plugin.description}</p>}
          <span className="plugin-facts">
            <TeamFacts plugin={plugin} />
            {use && !use.ready && <span>{s.using}</span>}
          </span>
          {stillUsed && <p className="skill-hint">{stillUsed}</p>}
        </div>
        {isServed(meta) && !source && (
          <div className="plugin-actions">
            <UseTeamPlugin plugin={plugin} use={use} projects={projects} actions={actions} />
            {use && (
              <>
                <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void actions.stop(id)}>
                  {s.stop}
                </button>
                <Switch
                  label={p.use(plugin.name)}
                  checked={use.enabled}
                  disabled={busy}
                  onChange={(enabled) => void actions.setEnabled(id, enabled)}
                />
              </>
            )}
          </div>
        )}
      </header>
      {use?.projects && (
        <p className="skill-hint">
          {s.projects}:{" "}
          {projects
            .filter((project) => use.projects?.includes(project.id))
            .map((project) => project.title)
            .join(", ")}
        </p>
      )}
      {actions.problem && <TeamProblemNote problem={actions.problem} team={team} />}
      {!content && <p role="status">{p.loading}</p>}
      {content && "problem" in content && <TeamProblemNote problem={content.problem} team={team} onRetry={retry} />}
      {skill && (
        <section className="plugin-section" aria-label={s.instructions}>
          <h2>{s.instructions}</h2>
          <pre className="plugin-reading">{visible(skill.instructions)}</pre>
        </section>
      )}
      {skill && skill.references.length > 0 && (
        <section className="plugin-section" aria-label={s.files}>
          <h2>{s.files}</h2>
          <ul className="plugin-names">
            {skill.references.map(({ name }) => (
              <li key={name}>{name}</li>
            ))}
          </ul>
        </section>
      )}
      {error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
      <div className="plugin-actions">
        {meta.mine && (
          <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void run(own)}>
            {s.edit}
          </button>
        )}
        {skill && (
          <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => void run(() => copyToApp(skill))}>
            {s.copy}
          </button>
        )}
      </div>
    </>
  );
}
