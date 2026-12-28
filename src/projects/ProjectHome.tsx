import { useRef, type ReactNode } from "react";
import { IconArrowUp, IconChevronDown, IconBook, IconFile, IconFolder, IconPlug, IconPlus } from "../icons";
import { useT } from "../i18n";
import { AttachmentTray, attachProblemText } from "../components/Attachments";
import type { Project } from "./store";
import type { useProjectHome } from "./useProjectHome";
import { useProjectStrings } from "./strings";
import { useHomeStrings } from "./homeStrings";
import "./home.css";

export type Resource = "instructions" | "files" | "plugins" | "folder";
export type Home = ReturnType<typeof useProjectHome> & { options: ReactNode };
const icons = { instructions: IconBook, files: IconFile, plugins: IconPlug, folder: IconFolder };
const resources = Object.keys(icons) as Resource[];

export function ProjectHome({ pluginCount, project, home, path, open, rename, create, remove, children }: {
  pluginCount: number; project: Project; home?: Home; path?: string; open: (key: Resource) => void;
  rename: () => void; create: () => void; remove: () => void; children: ReactNode;
}) {
  const t = useT();
  const s = useHomeStrings();
  const p = useProjectStrings();
  const input = useRef<HTMLTextAreaElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const folder = path?.split(/[\\/]/).pop() || path || p.unavailableFolder;
  const attach = home?.attach;
  const closeMenu = () => {
    const menu = root.current?.querySelector("details[open]");
    menu?.removeAttribute("open");
    menu?.querySelector("summary")?.focus();
    return menu;
  };
  function resource(key: Resource) { closeMenu(); open(key); }
  return <div ref={root} className="project-home">
    <header>
      <h1>{project.title}</h1>
      <details className="home-menu">
        <summary aria-label={s.actions}>•••</summary>
        <div>
          <button onClick={() => { closeMenu(); rename(); }}>{s.rename}</button>
          <button onClick={() => { closeMenu(); create(); }}>{p.add}</button>
          {resources.map(key => <button key={key} onClick={() => resource(key)}>{s[key]}</button>)}
          <button className="btn-danger" onClick={() => { closeMenu(); remove(); }}>{p.remove}</button>
        </div>
      </details>
    </header>
    <div className="home-columns">
      <div className="home-compose">
        {home && attach && <>
          <div className="home-box">
            <AttachmentTray items={attach.items} onRemove={attach.remove} disabled={home.busy}
              onFocusComposer={() => input.current?.focus()} />
            <textarea ref={input} value={home.text} onChange={e => home.change(e.target.value)}
              placeholder={s.placeholder} aria-label={s.placeholder} disabled={home.busy} onPaste={attach.paste}
              onKeyDown={e => {
                if (project.folderGrantId && e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  void home.submit(project);
                }
              }} />
            <div className="home-actions">
              <details className="home-menu">
                <summary aria-label={s.plus}><IconPlus size={19} /></summary>
                <div>
                  <button onClick={() => { closeMenu(); void attach.pick(); }}>{s.attach}</button>
                  <button onClick={() => resource("files")}>{s.projectFiles}</button>
                  <button onClick={() => resource("plugins")}>{s.projectPlugins}</button>
                </div>
              </details>
              <button className="home-send" aria-label={t.chat.send}
                disabled={!project.folderGrantId || home.busy || attach.reading || (!home.text.trim() && !attach.items.length)}
                onClick={() => void home.submit(project)}><IconArrowUp size={19} /></button>
            </div>
          </div>
          <div className="home-options">
            <button title={path} onClick={() => open("folder")}><IconFolder size={15} /> <span>{folder}</span><IconChevronDown size={13} /></button>
            {home.options}
          </div>
          {home.failed && <p role="alert">{p.saveError}</p>}
          {attach.problem && <p role="alert">{attachProblemText(t, attach.problem)}</p>}
        </>}
      </div>
      <aside className="home-resources" aria-label={s.resources}>
        {resources.map(key => {
          const Icon = icons[key];
          return <button key={key} onClick={() => open(key)}
            aria-label={key === "plugins" ? s.projectPlugins : key === "files" ? s.projectFiles : s[key]}
            title={key === "folder" ? path : undefined}>
            <Icon size={19} />{s[key]}<small aria-live="polite">{key === "folder" && folder}
              {key === "plugins" && pluginCount > 0 && (pluginCount === 1 ? "1 plugin" : pluginCount + " plugins")}
              {key === "files" && !!project.files?.length && p.fileCount(project.files.length)}</small>
            <span>{key === "folder" ? s.change : key === "instructions" && project.instructions ? s.edit : s.add}</span>
          </button>;
        })}
      </aside>
      {children}
    </div>
  </div>;
}
