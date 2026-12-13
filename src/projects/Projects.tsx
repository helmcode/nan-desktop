import { useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { ProjectProvider, useProjectLibrary } from "./ProjectProvider";
import { messageFiles, messageImages } from "./media";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconArrowLeft, IconFolder, IconPlus, IconX } from "../icons";
import { ImageLightbox } from "../imageEdit/ImageLightbox";
import type { ChatMessageRow, ConversationView } from "../types";
import { videoList } from "../video/api";
import { kinds, type Kind, type Project } from "./store";
import { useProjectStrings } from "./strings";
import "./projects.css";

type Props = {
  profileId: string;
  realm: string;
  orgId?: string;
  chats: ConversationView[];
  activeChat: number | null;
  onFile?: (path: string, conversationId: number) => void;
  onVideo: (id: string) => void;
  onChat: (id: number) => void;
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

function ProjectLibrary({ profileId, chats, activeChat, onVideo, onChat, onFile, onClose }: Props) {
  const s = useProjectStrings();
  const t = useT();
  const { projects, save } = useProjectLibrary()!;
  const [id, setId] = useState<string | null>(null);
  const project = projects?.find(p => p.id === id);
  const [action, setAction] = useState<"name" | "delete" | Kind | null>(null);
  const [name, setName] = useState("");
  const [saveError, setSaveError] = useState(false);
  const [selected, setSelected] = useState(activeChat);
  const [image, setImage] = useState<Item | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  const source = chats.find(c => c.id === selected)?.id ?? chats[0]?.id;
  const media = useMedia(profileId, project, action === "image" || action === "file" ? source : undefined, chats);
  const cancel = () => { setSaveError(false); setAction(null); };
  const show = (next: string | null) => { cancel(); setId(next); };
  const back = () => project ? show(null) : onClose();
  useEscape(!image, e => {
    e.preventDefault();
    if (action) cancel();
    else back();
  });

  if (!projects) return <section className="projects">
    <button className="btn btn-ghost" onClick={onClose}>{t.settings.back}</button>
    <p role="alert">{s.readError}</p>
  </section>;

  const persist = (next: Project[], target = id) => {
    if (!save(next)) { setSaveError(true); return; }
    show(target);
  };
  const update = (item: Project) => persist(projects.map(p => p.id === item.id ? item : p));
  const title = name.trim();
  const duplicate = projects.some(p => p.id !== id && p.title.toLowerCase() === title.toLowerCase());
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

  return <section className="projects" aria-label={s.title}>
    <div className="projects-body">
      <button className="btn btn-ghost btn-sm" onClick={back}>
        <IconArrowLeft size={15} />{project ? s.all : t.settings.back}
      </button>
      <header className="projects-row">
        <h1>{project?.title ?? s.title}</h1>
        {!action && <>
          <button className={project ? "btn btn-secondary btn-sm" : "btn btn-primary"}
            onClick={() => { setName(project?.title ?? ""); setAction("name"); }}>
            {project ? t.sidebar.rename : <><IconPlus size={16} />{s.add}</>}
          </button>
          {project && <button className="btn btn-ghost btn-sm" onClick={() => setAction("delete")}>{s.remove}</button>}
        </>}
      </header>
      {action === "name" && <form className="projects-row projects-panel" onSubmit={e => {
        e.preventDefault();
        if (!title || duplicate) return;
        if (project) update({ ...project, title });
        else {
          const created = { id: crypto.randomUUID(), title, links: [] };
          persist([created, ...projects], created.id);
        }
      }}>
        <label>{s.name}
          <input autoFocus maxLength={100} value={name} onChange={e => setName(e.target.value)} />
        </label>
        <button className="btn btn-primary" disabled={!title || duplicate}>{project ? s.save : s.create}</button>
        <button className="btn btn-secondary" type="button" onClick={cancel}>{s.cancel}</button>
        {duplicate && <p role="alert">{s.duplicate}</p>}
      </form>}
      {saveError && <p role="alert" className="inline-error">{s.saveError}</p>}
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
        {!action && <div className="projects-row">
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
                  case "chat": onChat(Number(item.id)); break;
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
