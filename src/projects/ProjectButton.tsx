import { useEffect, useContext, useId, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconCheck, IconFolder, IconPlus, IconProjectFolder, IconX } from "../icons";
import { projectFileId } from "./media";
import { ChatFilesContext, ChatMediaContext, useProjectLibrary } from "./ProjectProvider";
import { hasProjectTitle, type Kind, type Link, type Project } from "./store";
import { useProjectStrings } from "./strings";
import "./projects.css";

export { ProjectProvider } from "./ProjectProvider";

function ProjectNames({ projects }: { projects: Project[] }) {
  return <><span>{projects[0].title}</span>{projects.length > 1 && <small>+{projects.length - 1}</small>}</>;
}

export function ProjectChatTitle({ id, title }: { id: number; title: string }) {
  const links = useProjectLibrary()?.byItem.get("chat:" + id);
  const text = <span className="conv-title">{title}</span>;
  if (!links) return text;
  return <span className="project-chat-title">
    {text}
    <span className="project-chat-label" title={links.map(p => p.title).join(", ")}>
      <IconFolder size={13} /><ProjectNames projects={links} />
    </span>
  </span>;
}

type ButtonProps = { iconOnly?: boolean } & (
  | { kind: Exclude<Kind, "project">; id: string | number }
  | { kind: "image"; path: string }
);

export function ProjectButton(props: ButtonProps) {
  const library = useProjectLibrary();
  if (!library || library.loading) return null;
  if ("path" in props) return <ImageProjectButton path={props.path} iconOnly={props.iconOnly} />;
  return <Trigger key={JSON.stringify([library.key, props.kind, props.id])}
    link={{ kind: props.kind, id: String(props.id) }} iconOnly={props.iconOnly} />;
}

// Only link files declared by a tool. A path mentioned in an answer
// alone is not a project result. Resolve the last write of the open file.
export function FileProjectButton({ path }: { path: string }) {
  const row = useContext(ChatFilesContext).get(path);
  const [file, setFile] = useState<{ row: typeof row; path: string; id: string }>();
  useEffect(() => {
    if (!row || !crypto.subtle) return;
    let current = true;
    void projectFileId(row, path).then(id => {
      if (current) setFile({ row, path, id });
    }).catch(() => { if (current) setFile(undefined); });
    return () => { current = false; };
  }, [row, path]);
  return file && file.path === path && file.row === row ? <ProjectButton kind="file" id={file.id} iconOnly /> : null;
}

function ImageProjectButton({ path, iconOnly }: { path: string; iconOnly?: boolean }) {
  const id = useContext(ChatMediaContext).get(path);
  return id ? <ProjectButton kind="image" id={id} iconOnly={iconOnly} /> : null;
}

function Trigger({ link, iconOnly }: { link: Link; iconOnly?: boolean }) {
  const library = useProjectLibrary()!;
  const s = useProjectStrings();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLButtonElement>(null);
  const linked = library.byItem.get(link.kind + ":" + link.id) ?? [];
  const label = linked.length ? [s.manage, ...linked.map(p => p.title)].join(", ") : s.addTo;
  return <>
    <button ref={ref} type="button" className={`project-trigger ${iconOnly ? "icon-btn" : "btn btn-sm btn-ghost"}`}
      data-linked={!!linked.length} aria-haspopup="dialog" aria-expanded={open} aria-label={label} title={label}
      onClick={e => { e.stopPropagation(); setOpen(true); }}>
      <IconProjectFolder linked={linked.length > 0} size={iconOnly ? 20 : 18} />
      {!iconOnly && (linked.length ? <ProjectNames projects={linked} /> : <span>{s.addTo}</span>)}
    </button>
    {open && createPortal(<Picker link={link} linked={linked} close={() => {
      setOpen(false);
      ref.current?.focus();
    }} />, document.body)}
  </>;
}

function trapTab(e: KeyboardEvent<HTMLDivElement>) {
  if (e.key !== "Tab") return;
  const items = e.currentTarget.querySelectorAll<HTMLElement>("button:enabled,input:enabled");
  const first = items[0], last = items[items.length - 1];
  if (e.target === (e.shiftKey ? first : last)) {
    e.preventDefault();
    (e.shiftKey ? last : first).focus();
  }
}

function Picker({ link, linked, close }: { link: Link; linked: Project[]; close: () => void }) {
  const { projects, save, unverified, retry } = useProjectLibrary()!;
  const s = useProjectStrings();
  const t = useT();
  const titleId = useId();
  const [name, setName] = useState("");
  const [creating, setCreating] = useState(!projects?.length);
  const [error, setError] = useState(false);
  const title = name.trim();
  const duplicate = projects !== null && hasProjectTitle(projects, title);
  useEscape(true, e => { e.preventDefault(); close(); });

  function persist(next: Project[]) {
    if (save(next)) close();
    else setError(true);
  }

  return <div className="modal-backdrop project-picker-backdrop" role="presentation"
    onClick={e => e.stopPropagation()} onMouseDown={e => { if (e.target === e.currentTarget) close(); }}>
    <div className="modal project-picker" role="dialog" aria-modal="true" aria-labelledby={titleId}
      onKeyDown={trapTab}>
      <div className="projects-row">
        <h2 id={titleId}>{linked.length ? s.manage : s.addTo}</h2>
        <button type="button" autoFocus={!projects} className="icon-btn" aria-label={s.cancel} onClick={close}>
          <IconX size={16} />
        </button>
      </div>
      {!projects ? <>
        <p role="alert">{unverified ? s.orgError : s.readError}</p>
        {unverified && retry && <button className="btn btn-secondary" onClick={retry}>{t.app.tryAgain}</button>}
      </> : creating ? <form className="projects-panel" onSubmit={e => {
        e.preventDefault();
        e.stopPropagation();
        if (title && !duplicate) persist([{ id: crypto.randomUUID(), title, links: [link] }, ...projects]);
      }}>
        <label>{s.name}
          <input autoFocus maxLength={100} value={name} onChange={e => setName(e.target.value)} />
        </label>
        {duplicate && <p role="alert">{s.duplicate}</p>}
        <button className="btn btn-primary" disabled={!title || duplicate}>{s.createAndAdd}</button>
        {!!projects.length && <button type="button" className="btn btn-ghost"
          onClick={() => { setError(false); setCreating(false); }}>{s.all}</button>}
      </form> : <>
        <p>{linked.length ? s.selected : s.recent}</p>
        <div className="project-choices">
          {projects.map((p, index) => {
            const checked = linked.includes(p);
            return <button key={p.id} autoFocus={!index} className="project-open" aria-pressed={checked}
              type="button" onClick={() => {
                if (checked) {
                  persist(projects.map(item => item === p ? { ...p, links: p.links.filter(l =>
                    l.kind !== link.kind || l.id !== link.id) } : item));
                } else {
                  persist([{ ...p, links: [...p.links, link] }, ...projects.filter(item => item !== p)]);
                }
              }}>
              <IconFolder size={16} /><span>{p.title}</span>{checked && <IconCheck size={16} />}
            </button>;
          })}
        </div>
        <button type="button" className="btn btn-ghost" onClick={() => { setError(false); setCreating(true); }}>
          <IconPlus size={16} />{s.add}
        </button>
      </>}
      {error && <p role="alert" className="inline-error">{s.saveError}</p>}
    </div>
  </div>;
}
