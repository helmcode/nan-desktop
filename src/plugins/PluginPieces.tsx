// The connectors and skills of a plugin, with what adds, edits and removes
// them. A plugin being created shows them together; an installed one, in
// two sections.

import { useState, type ReactNode } from "react";
import { formFor, type ConnectorView } from "../connectors/types";
import { useStartOnce } from "../connectors/useStartOnce";
import { useT } from "../i18n";
import { IconPlus } from "../icons";
import { Confirm } from "./Confirm";
import { ConnectorDialog } from "./ConnectorDialog";
import { ConnectorPiece } from "./ConnectorPiece";
import { isStale, pluginErrorText } from "./errors";
import { ExportButton } from "./ExportButton";
import { SkillDialog, type UnsavedText } from "./SkillDialog";
import { SkillPiece } from "./SkillPiece";
import { usePluginStrings } from "./strings";
import { normalized, ownerOf, pieceCount, pluginUsing, type Piece, type PluginView, type SkillView } from "./types";
import { usePieces } from "./usePieces";

/** What a dialog is open for. `base` is the version of the plugin it shows,
 *  which stays the same if the plugin changes meanwhile. Once the user is
 *  told of the change, saving again starts from the version on screen. */
type Open = { base: string | null; stale?: boolean } & (
  | { kind: "connector"; edited: ConnectorView | null; needsClient: boolean }
  | { kind: "skill"; edited: SkillView | null; text?: UnsavedText }
);

export function PluginPieces({
  plugin,
  plugins,
  refresh,
  authorizeFirst = null,
  agree = (edit) => edit(),
  text = null,
  onUse,
  onRemoveLast,
}: {
  plugin: PluginView;
  /** The installed plugins, to tell when an address is repeated. */
  plugins: readonly PluginView[];
  refresh: () => Promise<void>;
  /** The connector to authorize as soon as the screen opens. */
  authorizeFirst?: string | null;
  /** Run what starts an edit, once the user agrees to its consequences. */
  agree?: (edit: () => void) => void;
  /** A skill to finish as soon as the screen opens. */
  text?: UnsavedText | null;
  /** Use a skill, by its id, in a new chat. Not given while it can't be. */
  onUse?: (skill: string) => void;
  /** Offer to delete the plugin, which cannot stay without pieces. A plugin
   *  being created can. */
  onRemoveLast?: () => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const pieces = usePieces(plugin, refresh);
  const [open, setOpen] = useState<Open | null>(() => text && { base: plugin.base, kind: "skill", edited: null, text });
  const [removing, setRemoving] = useState<{ base: string | null; piece: Piece; name: string } | null>(null);
  /** The connector whose server asked for an OAuth client ID. */
  const [clientless, setClientless] = useState<string | null>(null);
  const { base } = plugin;
  const errorText = (err: unknown): string => pluginErrorText(t, p, err, plugin.scope);
  const installed = plugin.scope !== "draft";

  const authorize = async (id: string): Promise<void> => {
    if (await pieces.authorize(id)) setClientless(id);
  };
  // A connector that was just added may reach the screen after its answer.
  const unregistered = open ? undefined : plugin.connectors.find((connector) => connector.id === clientless);
  if (unregistered) {
    setClientless(null);
    setOpen({ base, kind: "connector", edited: unregistered, needsClient: true });
  }
  useStartOnce(authorizeFirst !== null, () => {
    if (authorizeFirst !== null) void authorize(authorizeFirst);
  });

  /** Run `save` with the version that the open dialog starts from. */
  const from = async <T,>(save: (base: string | null) => Promise<T>): Promise<T> => {
    try {
      return await save(open?.stale ? base : (open?.base ?? null));
    } catch (err) {
      if (isStale(err)) setOpen((prev) => prev && { ...prev, stale: true });
      throw err;
    }
  };

  const remove = (piece: Piece, name: string): void => {
    if (onRemoveLast && pieceCount(plugin) === 1) onRemoveLast();
    else if (installed) setRemoving({ base, piece, name });
    else void pieces.remove(base, piece);
  };

  const connectors = plugin.connectors.map((connector) => (
    <ConnectorPiece
      key={connector.id}
      connector={connector}
      installed={installed}
      enabled={plugin.enabled}
      busy={pieces.busy}
      authorizing={pieces.authorizing(connector.id)}
      onAuthorize={() => void authorize(connector.id)}
      onCancelAuthorization={pieces.cancelAuthorization}
      onChange={(change) => void pieces.change(change)}
      onEdit={() => agree(() => setOpen({ base, kind: "connector", edited: connector, needsClient: false }))}
      onRemove={() => remove({ kind: "connector", id: connector.id }, connector.name)}
    />
  ));
  const skills = plugin.skills.map((skill) => (
    <SkillPiece
      key={skill.name}
      skill={skill}
      busy={pieces.busy}
      onUse={onUse && skill.id !== null ? onUse.bind(null, skill.id) : undefined}
      exporting={installed && <ExportButton plugin={plugin} skill={skill} />}
      onEdit={() => agree(() => setOpen({ base, kind: "skill", edited: skill }))}
      onRemove={() => remove({ kind: "skill", name: skill.name }, skill.title)}
    />
  ));
  const list = (label: string, rows: ReactNode[]) =>
    rows.length > 0 && (
      <ul className="plugin-pieces" aria-label={label}>
        {rows}
      </ul>
    );
  const add = (kind: Open["kind"]) => (
    <button
      type="button"
      className="btn btn-secondary btn-sm"
      disabled={pieces.busy}
      onClick={() =>
        agree(() =>
          setOpen(kind === "skill" ? { base, kind, edited: null } : { base, kind, edited: null, needsClient: false }),
        )
      }
    >
      <IconPlus size={14} />
      {p[kind].add}
    </button>
  );

  const edited = open?.kind === "connector" ? open.edited : null;
  return (
    <>
      {installed ? (
        <>
          <section className="plugin-section" aria-label={p.detail.connectors}>
            <h2>{p.detail.connectors}</h2>
            {list(p.detail.connectors, connectors)}
            <div className="plugin-actions">{add("connector")}</div>
          </section>
          <section className="plugin-section" aria-label={p.detail.skills}>
            <h2>{p.detail.skills}</h2>
            {list(p.detail.skills, skills)}
            <div className="plugin-actions">{add("skill")}</div>
          </section>
        </>
      ) : (
        <section className="plugin-section" aria-label={p.form.pieces}>
          <h2>{p.form.pieces}</h2>
          {pieceCount(plugin) === 0 && <p>{p.form.piecesHint}</p>}
          {list(p.form.pieces, [...connectors, ...skills])}
          <div className="plugin-actions">
            {add("connector")}
            {add("skill")}
          </div>
        </section>
      )}
      {pieces.error !== null && (
        <p className="inline-error" role="alert">
          {errorText(pieces.error)}
        </p>
      )}
      {open?.kind === "connector" && (
        <ConnectorDialog
          initial={edited && formFor(edited)}
          needsClient={open.needsClient}
          others={plugin.connectors.filter((other) => other.id !== edited?.id).map((other) => other.name)}
          urlNote={(url) => {
            const wanted = normalized(url);
            if (!wanted) return null;
            const same = plugin.connectors.find((c) => c.id !== edited?.id && normalized(c.url) === wanted);
            if (same) return p.connector.samePlugin(same.name);
            const other = pluginUsing(url, plugins, ownerOf(plugin));
            return other === null ? null : p.connector.repeated(other);
          }}
          onSave={(form, force) => from((version) => pieces.saveConnector(version, form, force))}
          onSaved={(id, needsAuthorization) => {
            setOpen(null);
            if (needsAuthorization) void authorize(id);
          }}
          errorText={errorText}
          onClose={() => setOpen(null)}
        />
      )}
      {open?.kind === "skill" && (
        <SkillDialog
          skill={open.edited}
          text={open.text}
          onSave={(skill) => from((version) => pieces.saveSkill(version, skill))}
          errorText={errorText}
          onClose={() => setOpen(null)}
        />
      )}
      {removing && (
        <Confirm
          title={p.piece.removeTitle(removing.name)}
          body={removing.piece.kind === "connector" ? p.piece.removeConnector : p.piece.removeSkill}
          confirmLabel={p.piece.removeConfirm}
          onCancel={() => setRemoving(null)}
          onConfirm={() => {
            setRemoving(null);
            void pieces.remove(removing.base, removing.piece);
          }}
        />
      )}
    </>
  );
}
