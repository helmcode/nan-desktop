import { useRef, useState } from "react";
import { ProjectProvider, useProjectLibrary } from "./ProjectProvider";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconArrowLeft, IconFolder, IconPlus } from "../icons";
import type { PluginRoute, UseInChat } from "../plugins/PluginScreen";
import { ProjectPlugins, ProjectPluginScreen } from "../plugins/ProjectPlugins";
import type { PluginView } from "../plugins/types";
import type { ConversationView, GrantView } from "../types";
import { hasProjectTitle, type Project } from "./store";
import { useProjectStrings } from "./strings";
import "./projects.css";

type Props = {
  profileId: string;
  realm: string;
  orgId?: string;
  chats: ConversationView[];
  initialProjectId?: string;
  navigate?: (id?: string) => void;
  folders?: GrantView[];
  onAddFolder?: () => Promise<GrantView | null>;
  onForgetProject?: (id: string) => Promise<void>;
  onBindFolder?: (id: string, grantId: string | null) => Promise<void>;
  folderError?: boolean;
  onNewChat?: (project: Project) => void;
  onOpenPlugins?: () => void;
  onUseSkill: UseInChat;
  onChat: (id: number, project: Project) => void;
  onClose: () => void;
};

export function Projects(props: Props) {
  const s = useProjectStrings();
  const t = useT();
  const library = useProjectLibrary();
  if (!library) {
    return <ProjectProvider profileId={props.profileId} realm={props.realm} orgId={props.orgId}>
      <Projects {...props} />
    </ProjectProvider>;
  }
  if (library.loading || library.unverified) {
    return <section className="projects">
      <div className="projects-body">
        <button className="btn btn-ghost" onClick={props.onClose}>{t.settings.back}</button>
        <p role="status">{library.loading ? s.loading : s.orgError}</p>
        {!library.loading && library.retry &&
          <button className="btn btn-secondary" onClick={library.retry}>{t.app.tryAgain}</button>}
      </div>
    </section>;
  }
  return <ProjectLibrary key={library.key} {...props} />;
}

function ProjectLibrary({ profileId, chats, onChat, onClose,
  initialProjectId, navigate, folders = [], onAddFolder, onBindFolder, onForgetProject, folderError, onNewChat, onOpenPlugins, onUseSkill }: Props) {
  const s = useProjectStrings();
  const t = useT();
  const { projects, save } = useProjectLibrary()!;
  const [id, setId] = useState<string | null>(initialProjectId ?? null);
  const project = projects?.find(p => p.id === id);
  const [action, setAction] = useState<"name" | "delete" | null>(initialProjectId === "" ? "name" : null);
  const available = folders.filter(folder => folder.profile_id === profileId && folder.scope === "folder");
  const workingFolder = available.find(folder => folder.id === project?.folderGrantId);
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const binding = useRef(false);
  const [plugin, setPlugin] = useState<PluginRoute | null>(null);
  const [createdPlugin, setCreatedPlugin] = useState<PluginView | null>(null);
  const cancel = () => { setSaveError(""); setAction(null); };
  const show = (next: string | null) => { cancel(); setCreatedPlugin(null); setId(next); navigate?.(next ?? undefined); };
  const back = () => project ? show(null) : onClose();
  useEscape(!plugin, e => {
    e.preventDefault();
    if (binding.current) return;
    if (action) cancel();
    else back();
  });

  if (!projects) return <section className="projects">
    <button className="btn btn-ghost" onClick={onClose}>{t.settings.back}</button>
    <p role="alert">{s.readError}</p>
  </section>;

  const persist = async (next: Project[], target = id) => {
    if (binding.current) return;
    const projectId = project?.id ?? target;
    const before = project?.folderGrantId ?? null;
    const after = next.find(row => row.id === projectId)?.folderGrantId ?? null;
    const deleting = !!project && !next.some(row => row.id === projectId);
    const bind = before !== after ? onBindFolder : undefined;
    const forget = deleting ? onForgetProject : undefined;
    if (!projectId || (!bind && !forget)) {
      if (save(next)) show(target);
      else setSaveError(s.saveError);
      return;
    }
    binding.current = true;
    setSaving(true);
    setSaveError("");
    try {
      if (bind) await bind(projectId, after);
      if (!save(next)) {
        if (bind) await bind(projectId, before);
        setSaveError(s.saveError);
        return;
      }
      show(target);
      if (forget) {
        try {
          await forget(projectId);
        } catch {
          setSaveError(s.forgetError);
        }
      }
    } catch {
      setSaveError(s.bindError);
    } finally {
      binding.current = false;
      setSaving(false);
    }
  };
  const update = (item: Project) => persist(projects.map(p => p.id === item.id ? item : p));
  const conversations = chats.filter(chat => project?.conversationIds.includes(chat.id));

  if (project && plugin) return <ProjectPluginScreen route={plugin} project={project} projects={projects}
    onRoute={setPlugin} onUse={(_, skill) => onUseSkill(skill, project)} onDone={created => { setPlugin(null); setCreatedPlugin(created ?? null); }} />;

  return <section className="projects" aria-label={s.title} aria-busy={saving} inert={saving}>
    <div className="projects-body">
      <button className="btn btn-ghost btn-sm" onClick={back}>
        <IconArrowLeft size={15} />{project ? s.all : t.settings.back}
      </button>
      <header className="projects-row">
        <h1>{project?.title ?? s.title}</h1>
        {!action && (project || !navigate) && <>
          <button className={project ? "btn btn-secondary btn-sm" : "btn btn-primary"}
            onClick={() => setAction("name")}>
            {project ? s.edit : <><IconPlus size={16} />{s.add}</>}
          </button>
          {project && <button className="btn btn-ghost btn-sm" onClick={() => setAction("delete")}>{s.remove}</button>}
        </>}
      </header>
      {action === "name" && <ProjectForm project={project} projects={projects} folders={available} saving={saving} folderError={folderError}
        onAddFolder={onAddFolder} cancel={cancel} submit={(title, folderGrantId) => {
          if (project) update({ ...project, title, folderGrantId });
          else {
            const created = { id: crypto.randomUUID(), title, folderGrantId, lastUsed: Date.now(), conversationIds: [] };
            persist([created, ...projects], created.id);
          }
        }} />}
      {saveError && <p role="alert" className="inline-error">{saveError}</p>}
      {!project ? <>
        {!projects.length && <p>{s.empty}</p>}
        <div className="projects-grid">
          {projects.map(p => <button className="project-card" key={p.id} onClick={() => show(p.id)} aria-label={p.title}>
            <IconFolder size={22} />
            <strong>{p.title}</strong>
            <span>{s.count(chats.filter(chat => p.conversationIds.includes(chat.id)).length)}</span>
          </button>)}
        </div>
      </> : <>
        {action === "delete" && <div className="projects-row projects-panel">
          <p>{s.question}</p>
          <button className="btn btn-secondary" autoFocus onClick={cancel}>{s.cancel}</button>
          <button className="btn btn-ghost btn-danger" onClick={() => persist(projects.filter(p => p !== project), null)}>
            {s.confirm}
          </button>
        </div>}
        {!action && project.folderGrantId && <div className="project-folder">
          <IconFolder size={16} />
          <span>{workingFolder?.canonical_path ?? s.unavailableFolder}</span>
        </div>}
        {!action && <div className="projects-row">
          {onNewChat && <button className="btn btn-primary btn-sm" onClick={() => onNewChat(project)}>
            <IconPlus size={14} />{t.sidebar.newChat}
          </button>}
        </div>}
        {!action && <ProjectPlugins project={project} projects={projects} created={createdPlugin}
          onRoute={setPlugin} onOpenAll={onOpenPlugins} />}
        {!conversations.length && !action && <p>{s.hint}</p>}
        {conversations.map(chat => <div key={chat.id} className="projects-row project-item">
          <button className="project-open" onClick={() => onChat(chat.id, project)}>
            {chat.title || t.sidebar.newChat}
          </button>
        </div>)}
      </>}
    </div>
  </section>;
}

type ProjectFormProps = {
  project?: Project;
  projects: Project[];
  folders: GrantView[];
  onAddFolder?: Props["onAddFolder"];
  folderError?: boolean;
  saving: boolean;
  cancel: () => void;
  submit: (title: string, folderGrantId?: string) => void;
};

function ProjectForm({ project, projects, folders, onAddFolder, saving, folderError, cancel, submit }: ProjectFormProps) {
  const s = useProjectStrings();
  const [name, setName] = useState(project?.title ?? "");
  const [folderId, setFolderId] = useState(project?.folderGrantId ?? "");
  const [picked, setPicked] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [error, setError] = useState(false);
  const title = name.trim();
  const duplicate = hasProjectTitle(projects, title, project?.id);
  const unavailable = !!folderId && !folders.some(f => f.id === folderId);
  const disabled = saving || !title || duplicate || choosing || (unavailable && folderId !== project?.folderGrantId);

  async function choose() {
    setError(false);
    setPicked(false);
    setChoosing(true);
    try {
      const folder = await onAddFolder?.();
      if (folder?.scope === "folder") setFolderId(folder.id);
    } catch {
      setError(true);
    } finally {
      setPicked(true);
      setChoosing(false);
    }
  }

  return <form className="projects-panel project-form" onSubmit={e => {
    e.preventDefault();
    if (!disabled) submit(title, folderId || undefined);
  }}>
    <label>{s.name}
      <input autoFocus maxLength={100} value={name} onChange={e => setName(e.target.value)} />
    </label>
    {duplicate && <p role="alert">{s.duplicate}</p>}
    <div className="projects-row">
      <label>{s.folder}
        <select value={folderId} disabled={choosing} onChange={e => { setError(false); setPicked(false); setFolderId(e.target.value); }}>
          <option value="">{s.noFolder}</option>
          {unavailable && <option value={folderId} disabled>{s.unavailableFolder}</option>}
          {folders.map(f => <option key={f.id} value={f.id}>{f.canonical_path}</option>)}
        </select>
      </label>
      {onAddFolder && <button type="button" className="btn btn-secondary" disabled={choosing} onClick={choose}>
        <IconFolder size={15} />{s.choose}
      </button>}
    </div>
    {(error || (picked && folderError)) && <p role="alert" className="inline-error">{s.folderError}</p>}
    {folderId && !unavailable && <p>{s.folderHint}</p>}
    <div className="projects-row">
      <button className="btn btn-primary" disabled={disabled}>{project ? s.save : s.create}</button>
      <button className="btn btn-secondary" type="button" onClick={cancel}>{s.cancel}</button>
    </div>
  </form>;
}
