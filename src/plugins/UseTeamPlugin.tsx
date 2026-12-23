// The button that puts a plugin of the team in use, or changes where it is
// used. With projects, it first asks where.

import { useState, type FormEvent } from "react";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { teamProblemText } from "../skills/SkillsView";
import { Dialog } from "./Dialog";
import { Editable } from "./Editable";
import { usePluginStrings } from "./strings";
import type { TeamPlugin, Use } from "./teamAdapter";
import type { TeamActions } from "./useTeam";

export function UseTeamPlugin({
  plugin,
  use,
  projects,
  actions,
}: {
  plugin: TeamPlugin;
  use: Use | null;
  projects: readonly Project[];
  actions: TeamActions;
}) {
  const s = usePluginStrings().team;
  const [asking, setAsking] = useState(false);
  const busy = actions.busy(plugin.id);
  if (use && projects.length === 0 && use.projects === null) return null;
  return (
    <>
      <button
        type="button"
        className={`btn btn-sm ${use ? "btn-ghost" : "btn-secondary"}`}
        aria-label={use ? undefined : s.useOne(plugin.name)}
        disabled={busy}
        onClick={() => (!use && projects.length === 0 ? void actions.use(plugin.id, null) : setAsking(true))}
      >
        {busy && !use ? s.using : use ? s.change : s.use}
      </button>
      {asking && (
        <WhereDialog plugin={plugin} use={use} projects={projects} actions={actions} onClose={() => setAsking(false)} />
      )}
    </>
  );
}

function WhereDialog({
  plugin,
  use,
  projects,
  actions,
  onClose,
}: {
  plugin: TeamPlugin;
  use: Use | null;
  projects: readonly Project[];
  actions: TeamActions;
  onClose: () => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.team;
  const [everywhere, setEverywhere] = useState(!use?.projects);
  const [chosen, setChosen] = useState<readonly string[]>(() =>
    projects.flatMap(({ id }) => (use?.projects?.includes(id) ? [id] : [])),
  );
  const [tried, setTried] = useState(false);
  const busy = actions.busy(plugin.id);
  const problem = tried ? actions.problemOf(plugin.id) : null;

  const onSubmit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    setTried(true);
    if (await actions.use(plugin.id, everywhere ? null : [...chosen])) onClose();
  };

  const option = (all: boolean, title: string, hint: string) => (
    <label className="plugin-option">
      <input type="radio" name="team-where" checked={everywhere === all} onChange={() => setEverywhere(all)} />
      <span className="plugin-text">
        <strong>{title}</strong>
        <span className="skill-hint">{hint}</span>
      </span>
    </label>
  );

  return (
    <Dialog title={s.where(plugin.name)} busy={busy} onClose={onClose}>
      <form className="connector-form" onSubmit={(e) => void onSubmit(e)}>
        <Editable disabled={busy}>
          <div className="plugin-destination" role="radiogroup" aria-label={s.where(plugin.name)}>
            {option(true, p.destination.app, p.destination.appHint)}
            {option(false, s.onlyIn, s.onlyInHint)}
          </div>
          {!everywhere && (
            <fieldset className="plugin-destination">
              <legend>{s.projects}</legend>
              {projects.map(({ id, title }) => (
                <label key={id} className="plugin-check">
                  <input
                    type="checkbox"
                    checked={chosen.includes(id)}
                    onChange={(e) =>
                      setChosen(e.target.checked ? [...chosen, id] : chosen.filter((other) => other !== id))
                    }
                  />
                  <span>{title}</span>
                </label>
              ))}
            </fieldset>
          )}
        </Editable>
        {problem && (
          <p className="inline-error" role="alert">
            {teamProblemText(t, problem)}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" className="btn btn-ghost" onClick={onClose} disabled={busy}>
            {p.form.cancel}
          </button>
          <button type="submit" className="btn btn-primary" disabled={busy || (!everywhere && chosen.length === 0)}>
            {busy ? s.using : use ? s.save : s.use}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
