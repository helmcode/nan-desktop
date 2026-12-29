import { useExistingFolder } from "./useExistingFolder";
import { useProjectLibrary } from "./ProjectProvider";
import { releaseFolder } from "./api";
import type { Resource } from "./ProjectHome";
import { IconPanel } from "../icons";
import type { ConversationView } from "../types";
import { Dialog } from "../plugins/Dialog";
import { useProjectStrings } from "./strings";
import { useHomeStrings } from "./homeStrings";
import type { useProjectWorkspace } from "./useProjectWorkspace";

export function ProjectHeader({ refresh, open, space, chat, back }: {
  refresh: () => Promise<void>;
  open: (key: Resource) => void; space: ReturnType<typeof useProjectWorkspace>; chat?: ConversationView; back: (id: string) => void;
}) {
  const s = useProjectStrings();
  const h = useHomeStrings();
  const project = space.project;
  const library = useProjectLibrary();
  const legacy = useExistingFolder(space.profile, project?.folderGrantId ? undefined : project, async grant => {
    if (!project || !library?.projects) return;
    try {
      await space.bind(project.id, grant);
      if (!library.save(library.projects.map(row => row.id === project.id ? { ...row, folderGrantId: grant } : row))) {
        await space.bind(project.id, null);
        throw Error("save failed");
      }
      await refresh();
    } finally { await releaseFolder(space.profile, grant); }
  }, library?.key ?? "");
  if (!project) return space.ambiguous.length && chat ? <Dialog title={h.choose} busy={false}
    onClose={() => back(space.ambiguous[0].id)}>
    {space.ambiguous.map(row => <button className="btn" key={row.id}
      onClick={() => { space.open(chat.id, row); space.touch(row.id); }}>{row.title}</button>)}
  </Dialog> : null;
  return <div className="chat-project">
    <button className="project-link" aria-label={s.project + " · " + project.title} onClick={() => back(project.id)}>
      {project.title}
    </button>
    {chat?.title && <><span aria-hidden="true" className="project-slash"> / </span><span className="project-chat-title">{chat.title}</span></>}
    {(legacy.missing || space.unavailable) && <button className="btn btn-ghost" onClick={() => open("folder")}>
      {s.unavailableFolder}
    </button>}
    <details className="home-menu">
      <summary aria-label={h.resources}><IconPanel size={16} /></summary>
      <div>{(["instructions", "files", "plugins", "folder"] as const).map(key =>
        <button key={key} onClick={() => open(key)}>{h[key]}</button>)}</div>
    </details>
  </div>;
}
