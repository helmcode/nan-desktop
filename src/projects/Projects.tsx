import { useRef, useState } from "react";
import { ProjectProvider, useProjectLibrary } from "./ProjectProvider";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { useOnScreen } from "../plugins/useOnScreen";
import { usePlugins } from "../plugins/usePlugins";
import { works } from "../plugins/types";
import { History } from "./History";
import { ProjectHome, type Home, type Resource } from "./ProjectHome";
import { useHomeStrings } from "./homeStrings";
import { IconArrowLeft, IconFolder } from "../icons";
import type { PluginRoute, UseInChat } from "../plugins/PluginScreen";
import { ProjectPlugins, ProjectPluginScreen } from "../plugins/ProjectPlugins";
import type { PluginView } from "../plugins/types";
import type { ConversationView, GrantView } from "../types";
import { ProjectDialog } from "./ProjectDialog";
import { ChangeFolder } from "./ChangeFolder";
import { ProjectForm } from "./ProjectForm";
import { Files } from "./Files";
import { useProjectFiles } from "./useProjectFiles";
import { prepareFolder, syncFiles, releaseFolder } from "./api";
import { useExistingFolder } from "./useExistingFolder";
import { type Project } from "./store";
import { useProjectStrings } from "./strings";
import "./projects.css";

type Props = {
  profileId: string;
  realm: string;
  orgId?: string;
  chats: ConversationView[];
  initialProjectId?: string;
  initialPanel?: Resource;
  navigate?: (id?: string) => void;
  folders?: GrantView[];
  refreshFolders?: () => Promise<void>;
  onForgetProject?: (id: string) => Promise<void>;
  onBindFolder?: (id: string, grantId: string | null) => Promise<void>;
  home?: Home;
  refresh?: () => void;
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
  initialPanel, initialProjectId, navigate, folders = [], refreshFolders, onBindFolder, onForgetProject, home, refresh, onOpenPlugins, onUseSkill }: Props) {
  const s = useProjectStrings();
  const t = useT();
  const h = useHomeStrings();
  const { projects, save, stage, key } = useProjectLibrary()!;
  const [id, setId] = useState<string | null>(initialProjectId ?? null);
  const project = projects?.find(p => p.id === id);
  useOnScreen(project ?? null);
  const library = usePlugins(project ? [project] : []);
  const count = library.value?.projects.find(p => p.project === id)?.plugins.filter(works).length ?? 0;
  const [action, setAction] = useState<"name" | "delete" | Resource | null>(initialProjectId === "" ? "name" : initialPanel ?? null);
  const available = folders.filter(folder => folder.profile_id === profileId && folder.scope === "folder");
  const workingFolder = available.find(folder => folder.id === project?.folderGrantId);
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const binding = useRef(false);
  const existing = useExistingFolder(profileId, project, async grant => {
    if (project) await update({ ...project, folderGrantId: grant });
  }, key);
  const [pending, setPending] = useState<Record<string, boolean>>({});
  const [plugin, setPlugin] = useState<PluginRoute | null>(null);
  const [createdPlugin, setCreatedPlugin] = useState<PluginView | null>(null);
  const creating = !project && action === "name";
  const selection = useProjectFiles(profileId, project, creating || action === "files",
    !saving && !plugin && (creating || action === "files" || (!!project && !action)), () => setAction("files"));
  const clear = () => {
    setPending({});
    setCreatedPlugin(null);
    selection.reset();
    setSaveError("");
    setAction(null);
  };
  const cancel = () => {
    clear();
    if (creating && initialProjectId === "") navigate?.();
    if (initialPanel) onClose();
  };
  const show = (next: string | null) => {
    clear();
    setId(next);
    if (initialPanel) onClose();
    else navigate?.(next ?? undefined);
  };
  const back = () => project && !navigate ? show(null) : onClose();
  useEscape(!plugin, e => {
    e.preventDefault();
    const menu = document.querySelector<HTMLElement>(".project-home details[open]");
    if (menu) { menu.removeAttribute("open"); menu.querySelector("summary")?.focus(); return; }
    if (binding.current) return;
    if (action) cancel();
    else back();
  });

  if (!projects) return <section className="projects">
    <button className="btn btn-ghost" onClick={onClose}>{t.settings.back}</button>
    <p role="alert">{s.readError}</p>
  </section>;

  const persist = async (next: Project[], target = id, tokens: string[] = []) => {
    if (binding.current) return;
    const projectId = project?.id ?? target;
    const before = project?.folderGrantId ?? null;
    const after = next.find(row => row.id === projectId)?.folderGrantId ?? null;
    const deleting = !!project && !next.some(row => row.id === projectId);
    let committed = false;
    const bind = before !== after ? onBindFolder : undefined;
    const forget = deleting ? onForgetProject : undefined;
    if (!projectId || (!bind && !forget && !tokens.length)) {
      if (save(next)) show(target);
      else setSaveError(s.saveError);
      return;
    }
    binding.current = true;
    setSaving(true);
    setSaveError("");
    try {
      if (bind) await bind(projectId, after);
      const finish = stage(next, tokens.length > 0);
      if (!finish) {
        if (bind) await bind(projectId, before);
        setSaveError(s.saveError);
        return;
      }
      if (tokens.length) {
        const destination = next.find(row => row.id === projectId);
        if (!destination) throw Error("missing project");
        try {
          await syncFiles(profileId, destination, tokens);
        } catch (error) {
          const restored = finish(false);
          if (bind) await bind(projectId, before);
          if (!restored) setSaveError(s.saveError);
          else if (String(error) === "exists") selection.warn(true);
          else setSaveError(s.copyError);
          return;
        }
      }
      if (!finish(true)) {
        if (bind) await bind(projectId, before);
        setSaveError(s.saveError);
        return;
      }
      committed = true;
      if (after) await refreshFolders?.();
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
      if (bind) {
        await releaseFolder(profileId, committed ? before : after).catch(() => setSaveError(s.bindError));
      }
      binding.current = false;
      setSaving(false);
    }
  };
  const update = (item: Project) => persist(projects.map(p => p.id === item.id ? item : p));
  const conversations = chats.filter(chat => project?.conversationIds.includes(chat.id));

  if (project && plugin) return <ProjectPluginScreen route={plugin} projects={projects}
    onRoute={setPlugin} onUse={(_, skill) => onUseSkill(skill, project)} onDone={created => { setPlugin(null); if (created) setCreatedPlugin(created); else cancel(); }} />;

  if (project && action === "plugins") return <ProjectPlugins pending={pending} set={setPending} library={library} close={cancel} project={project} projects={projects} created={createdPlugin}
            onRoute={setPlugin} onOpenAll={onOpenPlugins} />;

  return <section className="projects" aria-label={s.title} aria-busy={saving} inert={saving}>
    <div className="projects-body">
      {!project && <>
        <button className="btn btn-ghost btn-sm" onClick={back}><IconArrowLeft size={15} />{t.settings.back}</button>
        <header className="projects-row"><h1>{s.title}</h1>
          {!action && <button className="btn btn-primary" onClick={() => setAction("name")}>{s.add}</button>}
        </header>
      </>}
      {action === "name" && <ProjectForm project={project} projects={projects} selection={selection} profile={profileId} busy={saving}
        error={saveError} close={cancel} submit={async (title, instructions, token) => {
          if (project) return update({ ...project, title });
          if (binding.current) return;
          binding.current = true;
          setSaving(true);
          try {
            const folder = await prepareFolder(profileId, title, token);
            binding.current = false;
            const created = { id: crypto.randomUUID(), title, instructions, files: selection.saved, folderGrantId: folder.id, lastUsed: Date.now(), conversationIds: [] };
            await persist([created, ...projects], created.id, selection.tokens);
          } catch { setSaveError(s.folderError); }
          finally { binding.current = false; setSaving(false); }
        }} />}
      {saveError && (!action || action === "delete") && <p role="alert" className="inline-error">{saveError}</p>}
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
        {existing.missing && <div role="alert">{s.unavailableFolder}
          <button className="btn btn-ghost" onClick={existing.retry}>{t.app.tryAgain}</button>
        </div>}
        <ProjectHome pluginCount={count} project={project} home={home} path={existing.missing ? undefined : workingFolder?.canonical_path}
          open={key => { if (key === "files") selection.reset(); setAction(key); }}
          rename={() => setAction("name")} create={() => { show(""); setAction("name"); }}
          remove={() => setAction("delete")}>
          <History chats={conversations} open={id => onChat(id, project)} refresh={refresh} />
        </ProjectHome>
        {action === "folder" && <ChangeFolder project={project} profile={profileId} current={workingFolder?.canonical_path}
          saving={saving} error={saveError} save={update} close={cancel} />}
        {action === "files" && <ProjectDialog title={h.projectFiles} busy={saving} close={cancel}>
          <Files selection={selection} />
          {saveError && <p role="alert">{saveError}</p>}
          <div className="modal-actions">
            <button type="button" className="btn btn-secondary" onClick={cancel}>{s.cancel}</button>
            <button className="btn btn-primary" disabled={selection.picking || selection.duplicate}
              onClick={() => persist(projects.map(p => p === project ? { ...p, files: selection.saved } : p), id, selection.tokens)}>
              {s.save}
            </button>
          </div>
        </ProjectDialog>}
        {action === "instructions" && <ProjectDialog title={h.instructions} busy={saving} close={cancel}>
          <form className="project-form" onSubmit={e => {
            e.preventDefault();
            const value = String(new FormData(e.currentTarget).get("instructions")).trim();
            void update({ ...project, instructions: value });
          }}>
            <textarea name="instructions" autoFocus aria-label={h.instructions} rows={8} defaultValue={project.instructions} />
            {saveError && <p role="alert">{saveError}</p>}
            <div className="modal-actions">
              <button type="button" className="btn btn-secondary" onClick={cancel}>{s.cancel}</button>
              <button className="btn btn-primary">{s.save}</button>
            </div>
          </form>
        </ProjectDialog>}

      </>}
    </div>
  </section>;
}
