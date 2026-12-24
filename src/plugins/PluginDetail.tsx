// An installed plugin: its name and description, its switch, its pieces and
// deleting it. Every change is saved on its own.

import { useMemo, useState, type FormEvent } from "react";
import { Switch } from "../components/Switch";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import type { TeamProps } from "../skills/teamText";
import { deletePlugin, getPlugin, setPluginEnabled, updatePlugin } from "./api";
import { Confirm } from "./Confirm";
import { CopyDialog } from "./CopyDialog";
import { DetailsFields } from "./DetailsFields";
import { Editable } from "./Editable";
import { isStale, pluginErrorText, reviewReason } from "./errors";
import { ExportButton } from "./ExportButton";
import { PluginPieces } from "./PluginPieces";
import { StatusText } from "./StatusText";
import { useLeaveDialog } from "./useLeaveDialog";
import { usePluginStrings } from "./strings";
import { TeamShare } from "./TeamShare";
import { TeamWording } from "./teamWording";
import type { UseSkill } from "./PluginScreen";
import { projectOf, replacedIn, statusOf, works, type Owner, type PluginView } from "./types";
import { useFresh } from "./useFresh";

export function PluginDetail({
  owner,
  plugins,
  projects,
  team,
  authorize,
  onUse,
  onReview,
  onCopied,
  onDeleted,
}: {
  /** The same object while the screen is open. */
  owner: Owner;
  plugins: readonly PluginView[];
  projects: readonly Project[];
  /** The team's library, if the user has one here. */
  team: TeamProps | null;
  /** The connector to authorize on opening, if any. */
  authorize: string | null;
  onUse: UseSkill;
  onReview: (project: string, dir: string) => void;
  /** Open the copy that was made in a project. */
  onCopied: (copy: PluginView) => void;
  onDeleted: () => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const { value: plugin, failed, refresh } = useFresh(useMemo(() => () => getPlugin(owner), [owner]));
  /** `stale`: the user was told that the plugin changed, so saving again
   *  starts from the version on screen. */
  const [editing, setEditing] = useState<{
    base: string | null;
    stale?: boolean;
    name: string;
    description: string;
  } | null>(null);
  /** The version that the user was asked whether to delete. */
  const [deleting, setDeleting] = useState<{ base: string | null } | null>(null);
  /** The version that is being copied to a project. */
  const [copying, setCopying] = useState<string | null>(null);
  /** The edit that waits for the user to agree to move the plugin. */
  const [moving, setMoving] = useState<(() => void) | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  /** Whether the plugin was shown whole. It stays so if it changes meanwhile,
   *  which keeps what the user is writing. */
  const [whole, setWhole] = useState(false);
  if (plugin?.approval === "approved" && !whole) setWhole(true);

  const written =
    editing !== null && (editing.name !== plugin?.name || editing.description !== (plugin.description ?? ""));
  const [question, leave] = useLeaveDialog(written, busy, { title: p.detail.leave, body: p.detail.leaveBody });

  if (!plugin || (failed && !whole)) return <p role={failed ? "alert" : "status"}>{failed ? p.gone : p.loading}</p>;

  /** Whether `job` went through. */
  const run = async (job: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      await job();
      return true;
    } catch (err) {
      setError(err);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const save = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    const base = editing?.stale ? plugin.base : editing?.base;
    if (!editing || !base) return;
    const details = { name: editing.name.trim(), description: editing.description.trim() };
    const saved = await run(async () => {
      try {
        await updatePlugin({ owner, base, ...details });
      } catch (err) {
        if (isStale(err)) setEditing({ ...editing, stale: true });
        throw err;
      }
    });
    if (saved) setEditing(null);
    await refresh();
  };

  /** Run `edit`, which takes the plugin out of where older versions look. */
  const agree = (edit: () => void): void => (plugin.legacy ? setMoving(() => edit) : edit());

  const status = statusOf(plugin);
  const facts = (
    <>
      <span className="plugin-facts">
        <span>{projectOf(owner, projects) ?? p.everywhere}</span>
        {status && <StatusText status={status} />}
      </span>
      {replacedIn(plugin, plugins, projects).map((title) => (
        <span key={title} className="skill-hint">
          {p.menu.taken(title)}
        </span>
      ))}
    </>
  );
  const notice = plugin.approval !== "approved" && owner.scope === "project" && (
    <>
      <p className="plugin-notice" role="status">
        {reviewReason(p, plugin.approval)}
      </p>
      <div className="plugin-actions">
        <button type="button" className="btn btn-primary" onClick={() => leave(() => onReview(owner.project, owner.dir))}>
          {p.review.action}
        </button>
      </div>
    </>
  );
  if (notice && !whole) {
    return (
      <>
        <header className="plugin-text">
          <h1>{plugin.name}</h1>
          {facts}
        </header>
        {notice}
      </>
    );
  }
  return (
    <>
      {question}
      {failed && (
        <p className="inline-error" role="alert">
          {p.gone}
        </p>
      )}
      {notice}
      {editing ? (
        <form className="plugin-section" onSubmit={(e) => void save(e)}>
          <h1>{plugin.name}</h1>
          <Editable disabled={busy}>
            <DetailsFields
              name={editing.name}
              description={editing.description}
              onChange={(field, value) => setEditing({ ...editing, [field]: value })}
            />
          </Editable>
          <div className="plugin-actions">
            <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setEditing(null)}>
              {p.form.cancel}
            </button>
            <button type="submit" className="btn btn-primary" disabled={busy || editing.name.trim() === ""}>
              {p.form.save}
            </button>
          </div>
        </form>
      ) : (
        <header className="plugin-head">
          <div className="plugin-text">
            <h1>{plugin.name}</h1>
            {plugin.description && <p>{plugin.description}</p>}
            {facts}
          </div>
          <div className="plugin-actions">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() =>
                agree(() => {
                  const { base, name, description } = plugin;
                  setEditing({ base, name, description: description ?? "" });
                })
              }
            >
              {p.detail.edit}
            </button>
            <Switch
              label={p.use(plugin.name)}
              checked={plugin.enabled}
              disabled={busy}
              onChange={(enabled) => void run(() => setPluginEnabled(owner, enabled)).then(refresh)}
            />
          </div>
        </header>
      )}
      {error !== null && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, error, owner.scope)}
        </p>
      )}
      {/* A piece saved now would make the version being edited an old one. */}
      <Editable disabled={editing !== null}>
        <PluginPieces
          plugin={plugin}
          plugins={plugins}
          refresh={refresh}
          authorizeFirst={authorize}
          agree={agree}
          onRemoveLast={() => setDeleting({ base: plugin.base })}
          onUse={works(plugin) ? (skill) => onUse(plugin, skill) : undefined}
        />
      </Editable>
      {team && !editing && (
        <TeamWording>
          <TeamShare team={team} plugin={plugin} reread={refresh} />
        </TeamWording>
      )}
      <div className="plugin-actions">
        {!editing && (
          <>
            <ExportButton plugin={plugin} />
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy || plugin.base === null}
              onClick={() => setCopying(plugin.base)}
            >
              {p.copy.action}
            </button>
          </>
        )}
        <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setDeleting({ base: plugin.base })}>
          {p.detail.delete}
        </button>
      </div>
      {copying !== null && (
        <CopyDialog
          plugin={plugin}
          base={copying}
          projects={projects.filter((project) => owner.scope !== "project" || project.id !== owner.project)}
          onCopied={onCopied}
          onClose={() => setCopying(null)}
        />
      )}
      {deleting && (
        <Confirm
          title={p.detail.confirm(plugin.name)}
          body={[
            p.detail.body(plugin.connectors.length, plugin.skills.length),
            ...(owner.scope === "project" ? [p.detail.shared] : []),
          ].join(" ")}
          confirmLabel={p.detail.confirmLabel}
          onCancel={() => setDeleting(null)}
          onConfirm={() => {
            setDeleting(null);
            void run(() => deletePlugin(owner, deleting.base)).then((deleted) => (deleted ? onDeleted() : refresh()));
          }}
        />
      )}
      {moving && (
        <Confirm
          title={p.detail.move}
          body={p.detail.moveBody}
          confirmLabel={p.detail.moveConfirm}
          onCancel={() => setMoving(null)}
          onConfirm={() => {
            setMoving(null);
            moving();
          }}
        />
      )}
    </>
  );
}
