import { useId, useRef, useState } from "react";
import { useT } from "../i18n";
import { useProjectLibrary } from "../projects/ProjectProvider";
import { confirmInstall, type InstallDraft } from "./api";
import { useInstallStrings } from "./installStrings";
import { ScopePicker, type SkillScope } from "./ScopePicker";
import { formatBytes, type Skill } from "./skills";
import "./skills.css";

type Destination = { id: string; title: string; folderGrantId?: string };
type Props = {
  draft: InstallDraft;
  activeProjectId?: string | null;
  initialConnected?: boolean;
  chat?: { conversationId: number; selectedGrantId: string | null; activeSkillTitle: string | null };
  onInstalled: (skill: Skill, projectId: string | null, use: boolean) => void;
  onCancel: () => void;
};

function errorText(error: unknown, s: ReturnType<typeof useInstallStrings>) {
  switch (error) {
    case "unmanaged": return s.unmanaged;
    case "invalid_name": return s.invalidName;
    case "folder_unavailable":
    case "project_unavailable": return s.unavailable;
    case "stale": return s.stale;
    case "expired": return s.expired;
    default: return s.failed;
  }
}

/** All sources share the same review. Only the core holds the draft bytes.
 * Keep old folder bindings out of a confirmation if a project was edited. */
export function InstallPreview({
  draft, activeProjectId, initialConnected, chat, onInstalled, onCancel,
}: Props) {
  const s = useInstallStrings();
  const t = useT().skills;
  const available: Destination[] = useProjectLibrary()?.projects ?? [];
  const [targets] = useState(() => available.filter(project => project.folderGrantId));
  const projects = targets.filter(target => available.some(project =>
    project.id === target.id && project.folderGrantId === target.folderGrantId && project.title === target.title));
  const [initial] = useState(() => activeProjectId && projects.some(p => p.id === activeProjectId) ? [activeProjectId] : null);
  const [name, setName] = useState(draft.name);
  const [connected, setConnected] = useState(draft.connected && (initialConnected ?? true));
  const [conflict, setConflict] = useState<string | null>(null);
  const [agreed, setAgreed] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const expired = failure === "expired" || failure === "stale";
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const nameHint = useId();
  const useHint = useId();
  const valid = /^[a-z0-9][a-z0-9-]{0,63}$/.test(name);

  function reset() {
    setConflict(null);
    setAgreed(false);
    if (!expired) setFailure(null);
  }

  function canUse(ids: SkillScope) {
    return !!chat && (ids === null || (ids.length === 1 && ids[0] === activeProjectId &&
      projects.some(p => p.id === activeProjectId && p.folderGrantId === chat.selectedGrantId)));
  }

  const disabled = !valid || expired || (!!conflict && !agreed);

  async function install(ids: SkillScope, use = false) {
    if (sending.current || disabled || (use && !canUse(ids))) return;
    const target = projects.find(p => p.id === ids?.[0]);
    if (ids !== null && !target?.folderGrantId) {
      setFailure("folder_unavailable");
      return;
    }
    const project = target?.folderGrantId ? { project_id: target.id, grant_id: target.folderGrantId } : null;
    sending.current = true;
    setBusy(true);
    reset();
    let skill: Skill;
    try {
      skill = await confirmInstall({
        draft_id: draft.draft_id, project, connected,
        ...(chat ? { conversation_id: chat.conversationId } : {}),
        replace_id: conflict, rename: name === draft.name ? null : name,
      });
    } catch (reason) {
      const token = typeof reason === "string" && reason.startsWith("conflict:") ? reason.slice("conflict:".length) : "";
      if (token) setConflict(token);
      else setFailure(reason ?? "unknown");
      return;
    } finally {
      sending.current = false;
      setBusy(false);
    }
    onInstalled(skill, project?.project_id ?? null, use);
  }

  return <div className="skill-form skill-install">
    <div>
      <h2>{draft.title}</h2>
      <p>{draft.description}</p>
    </div>
    <pre tabIndex={0} aria-label={t.instructionsLabel}>{draft.instructions}</pre>
    {draft.files.length > 0 && <ul className="skill-files" aria-label={t.filesLabel}>
      {draft.files.map(file => <li key={file.path} className="skill-file">
        <span>{file.path}</span><small>{formatBytes(file.bytes)}</small>
      </li>)}
    </ul>}
    <label className="skill-field">
      <span className="skill-label">{s.name}</span>
      <input className="text-input" value={name} disabled={busy} aria-invalid={!valid}
        aria-describedby={valid ? undefined : nameHint} onChange={event => {
          reset();
          setName(event.currentTarget.value);
        }} />
    </label>
    {!valid && <p className="inline-error" id={nameHint}>{s.syntax}</p>}
    <div>
      <label className="skill-scope-options">
        <input type="checkbox" checked={connected} disabled={busy || !draft.connected} onChange={event => {
          reset();
          setConnected(event.currentTarget.checked);
        }} />
        {s.connected}
      </label>
      {!connected && <p className="skill-hint">{t.connectedHint}</p>}
    </div>
    <ScopePicker projects={projects} initial={initial} busy={busy} onScopeChange={reset}
      onCancel={onCancel} onSave={install} action={{
        label: conflict ? s.replace : s.install, busyLabel: s.busy, disabled, destructive: !!conflict,
      }}
      extraAction={chat && (ids => {
        const eligible = canUse(ids);
        return <>
          <button type="button" className={conflict ? "btn btn-danger btn-sm" : "btn btn-secondary btn-sm"}
            aria-describedby={(!eligible || chat.activeSkillTitle) ? useHint : undefined}
            disabled={busy || disabled || !eligible} onClick={() => void install(ids, true)}>
            {conflict ? s.replaceHere : s.useHere}
          </button>
          {!eligible && <p id={useHint} className="skill-hint">{s.differentProject}</p>}
          {eligible && chat.activeSkillTitle && <p id={useHint} className="skill-hint">{s.replaces(chat.activeSkillTitle)}</p>}
        </>;
      })}>
      {projects.length < available.length || !projects.length ? <p className="skill-hint">{s.projects}</p> : null}
      {conflict && <p role="alert" className="skill-review-hint">{s.conflict}</p>}
      {conflict && <label>
        <input type="checkbox" checked={agreed} onChange={event => setAgreed(event.currentTarget.checked)} />
        {s.agree}
      </label>}
      {failure !== null && <p role="alert" className="inline-error">{errorText(failure, s)}</p>}
    </ScopePicker>
  </div>;
}
