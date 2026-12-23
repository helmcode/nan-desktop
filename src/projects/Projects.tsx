import { useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { ProjectProvider, useProjectLibrary } from "./ProjectProvider";
import { messageFiles, messageImages } from "./media";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconArrowLeft, IconFolder, IconPlus, IconX } from "../icons";
import { ImageLightbox } from "../imageEdit/ImageLightbox";
import type { PluginRoute, UseInChat } from "../plugins/PluginScreen";
import { ProjectPlugins, ProjectPluginScreen } from "../plugins/ProjectPlugins";
import type { PluginView } from "../plugins/types";
import type { ChatMessageRow, ConversationView, GrantView } from "../types";
import { videoList } from "../video/api";
import { hasProjectTitle, kinds, type Kind, type Project } from "./store";
import { useProjectStrings } from "./strings";
import "./projects.css";

type Props = {
  profileId: string;
  realm: string;
  orgId?: string;
  chats: ConversationView[];
  activeChat: number | null;
  initialProjectId?: string;
  onFile?: (path: string, conversationId: number) => void;
  onVideo: (id: string) => void;
  folders?: GrantView[];
  onAddFolder?: () => Promise<GrantView | null>;
  onForgetProject?: (id: string) => Promise<void>;
  onBindFolder?: (id: string, grantId: string | null) => Promise<void>;
  folderError?: boolean;
  onNewChat?: (project: Project) => void;
  onOpenPlugins?: () => void;
  onUseSkill?: UseInChat;
  onChat: (id: number, project: Project) => void;
  onClose: () => void;
};

type Item = { id: string; title: string; path?: string };

async function chatMedia(conversationId: number) {
  const rows = await invoke<ChatMessageRow[]>("messages_list", { conversationId });
  const chat = rows.filter(row => row.conversation_id === conversationId);
  const files = (await Promise.all(chat.map(messageFiles))).flat();
  return { images: chat.flatMap(messageImages), files: [...new Map(files.map(file => [file.id, file])).values()] };
}

// Fetch chat media only for the chosen chat and those with links in this
// project. Keep the lightweight references, never full transcripts.
function useMedia(profileId: string, project: Project | undefined, source: number | undefined, chats: ConversationView[]) {
  const [media, setMedia] = useState<Map<number, Awaited<ReturnType<typeof chatMedia>> | null>>(() => new Map());
  const [videos, setVideos] = useState<Item[] | null>();
  useEffect(() => {
    if (!project?.id) return;
    let alive = true;
    videoList(profileId).then((list) => { if (alive) setVideos(list); })
      .catch(() => { if (alive) setVideos(null); });
    return () => { alive = false; };
  }, [profileId, project?.id]);

  const ids = new Set(project?.links.filter(l => l.kind === "image" || l.kind === "file").map(l => Number(l.id.split(":")[0])));
  if (source !== undefined) ids.add(source);
  const needed = chats.filter(c => ids.has(c.id)).map(c => c.id).join(",");
  useEffect(() => {
    let alive = true;
    async function load() {
      for (const id of needed.split(",").filter(Boolean).map(Number)) {
        const items = await chatMedia(id).catch(() => null);
        if (!alive) return;
        setMedia(prev => new Map(prev).set(id, items));
      }
    }
    void load();
    return () => { alive = false; };
  }, [needed, project?.id]);
  const shown = chats.filter(c => ids.has(c.id)).map(c => media.get(c.id));
  return {
    images: shown.flatMap(list => list?.images ?? []),
    files: shown.flatMap(list => list?.files ?? []),
    videos: videos ?? [],
    failed: videos === null || shown.includes(null),
    loading: (kind: Kind) => ((kind === "image" || kind === "file") && shown.includes(undefined)) ||
      (kind === "video" && videos === undefined),
  };
}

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

function ProjectLibrary({ profileId, chats, activeChat, onVideo, onChat, onFile, onClose,
  initialProjectId, folders = [], onAddFolder, onBindFolder, onForgetProject, folderError, onNewChat, onOpenPlugins, onUseSkill = () => undefined }: Props) {
  const s = useProjectStrings();
  const t = useT();
  const { projects, save } = useProjectLibrary()!;
  const [id, setId] = useState<string | null>(initialProjectId ?? null);
  const project = projects?.find(p => p.id === id);
  const [action, setAction] = useState<"name" | "delete" | Kind | null>(null);
  const available = folders.filter(folder => folder.profile_id === profileId && folder.scope === "folder");
  const workingFolder = available.find(folder => folder.id === project?.folderGrantId);
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const binding = useRef(false);
  const [selected, setSelected] = useState(activeChat);
  const [image, setImage] = useState<Item | null>(null);
  const [plugin, setPlugin] = useState<PluginRoute | null>(null);
  const [createdPlugin, setCreatedPlugin] = useState<PluginView | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  const source = chats.find(c => c.id === selected)?.id ?? chats[0]?.id;
  const media = useMedia(profileId, project, action === "image" || action === "file" ? source : undefined, chats);
  const cancel = () => { setSaveError(""); setAction(null); };
  const show = (next: string | null) => { cancel(); setCreatedPlugin(null); setId(next); };
  const back = () => project ? show(null) : onClose();
  useEscape(!image && !plugin, e => {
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
  const items: Record<Kind, Item[]> = {
    project: projects.filter(p => p.id !== id),
    chat: chats.map(c => ({ id: String(c.id), title: c.title || t.sidebar.newChat })),
    video: media.videos,
    image: media.images,
    file: media.files,
  };
  const picker = action === "name" || action === "delete" ? null : action;
  const choices = picker ? items[picker].filter(item =>
    ((picker !== "image" && picker !== "file") || item.id.startsWith(source + ":")) &&
    !project?.links.some(link => link.kind === picker && link.id === item.id)) : [];

  if (project && plugin) return <ProjectPluginScreen route={plugin} project={project} projects={projects}
    onRoute={setPlugin} onUse={(_, skill) => onUseSkill(skill, project)} onDone={created => { setPlugin(null); setCreatedPlugin(created ?? null); }} />;

  return <section className="projects" aria-label={s.title} aria-busy={saving} inert={saving}>
    <div className="projects-body">
      <button className="btn btn-ghost btn-sm" onClick={back}>
        <IconArrowLeft size={15} />{project ? s.all : t.settings.back}
      </button>
      <header className="projects-row">
        <h1>{project?.title ?? s.title}</h1>
        {!action && <>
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
            const created = { id: crypto.randomUUID(), title, folderGrantId, links: [] };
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
            <span>{s.count(p.links.length)}</span>
          </button>)}
        </div>
      </> : <>
        {action === "delete" && <div className="projects-row projects-panel">
          <p>{s.question}</p>
          <button className="btn btn-secondary" autoFocus onClick={cancel}>{s.cancel}</button>
          <button className="btn btn-ghost btn-danger" onClick={() => persist(projects.filter(p => p !== project)
            .map(p => ({ ...p, links: p.links.filter(l => l.kind !== "project" || l.id !== id) })), null)}>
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
          {kinds.filter(kind => kind !== "file" || onFile).map(kind => <button className="btn btn-secondary btn-sm" key={kind} onClick={() => setAction(kind)}>
            <IconPlus size={14} />{s.link[kind]}
          </button>)}
        </div>}
        {media.failed && <p role="alert" className="inline-error">{s.loadError}</p>}
        {picker && <div className="projects-panel">
          <div className="projects-row">
            <h2>{s.link[picker]}</h2>
            <button autoFocus className="btn btn-ghost btn-sm" onClick={cancel}>{s.cancel}</button>
          </div>
          {(picker === "image" || picker === "file") && chats.length > 0 && <label>{picker === "file" ? s.fileSource : s.source}
            <select value={source} onChange={e => setSelected(Number(e.target.value))}>
              {chats.map(c => <option key={c.id} value={c.id}>{c.title || t.sidebar.newChat}</option>)}
            </select>
          </label>}
          <div className="projects-options">
            {choices.map(item => <button key={item.id} className="project-open" onClick={() =>
              persist([{ ...project, links: [...project.links, { kind: picker, id: item.id }] }, ...projects.filter(p => p !== project)])}>
              {picker === "image" && item.path && <img loading="lazy" src={convertFileSrc(item.path)} alt="" />}
              {item.title}
            </button>)}
            {!choices.length && <p role="status">{media.loading(picker) ? s.loading : s.none[picker]}</p>}
          </div>
        </div>}
        {!action && <ProjectPlugins project={project} projects={projects} created={createdPlugin}
          onRoute={setPlugin} onOpenAll={onOpenPlugins} />}
        {!project.links.length && !action && <p>{s.hint}</p>}
        <div>
          {project.links.map(link => {
            const item = items[link.kind].find(i => i.id === link.id);
            const label = item?.title ?? (media.loading(link.kind) ? s.loading : s.unavailable[link.kind]);
            return <div key={link.kind + link.id} className="projects-row project-item">
              <button className="project-open" disabled={!item || (link.kind === "file" && !onFile)} aria-label={label} onClick={e => {
                if (!item) return;
                switch (link.kind) {
                  case "project": show(item.id); break;
                  case "chat": onChat(Number(item.id), project); break;
                  case "video": onVideo(item.id); break;
                  case "file": if (item.path) onFile?.(item.path, Number(item.id.split(":")[0])); break;
                  case "image": opener.current = e.currentTarget; setImage(item); break;
                }
              }}>
                {link.kind === "image" && item?.path && <img loading="lazy" src={convertFileSrc(item.path)} alt="" />}
                <span><small>{s.type[link.kind]}</small>{label}</span>
              </button>
              <button className="icon-btn" title={s.unlink(label)} aria-label={s.unlink(label)}
                onClick={() => update({ ...project, links: project.links.filter(l => l !== link) })}>
                <IconX size={15} />
              </button>
            </div>;
          })}
        </div>
      </>}
    </div>
    {image?.path && <ImageLightbox path={image.path} label={image.title}
      onClose={() => { setImage(null); opener.current?.focus(); }} />}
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
