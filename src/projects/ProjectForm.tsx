import { DialogFooter } from "../components/ui/dialog";
import { useState } from "react";
import { hasProjectTitle, type Project } from "./store";
import { Files, type FileSelection } from "./Files";
import { ProjectDialog } from "./ProjectDialog";
import { pickFolder, type Pick } from "./api";
import { useProjectStrings } from "./strings";
import { useHomeStrings } from "./homeStrings";

export function ProjectForm({ project, projects, profile, busy, selection, error, close, submit }: {
  project?: Project; projects: Project[]; profile: string; selection: FileSelection; busy: boolean; error: string;
  close: () => void; submit: (title: string, instructions: string, token?: string) => void;
}) {
  const s = useProjectStrings();
  const h = useHomeStrings();
  const [name, setName] = useState(project?.title ?? "");
  const [instructions, setInstructions] = useState("");
  const [picked, setPicked] = useState<Pick>();
  const [choosing, choose] = useState(false);
  const [failed, fail] = useState(false);
  const title = name.trim();
  const duplicate = hasProjectTitle(projects, title, project?.id);
  const disabled = selection.duplicate || selection.picking || busy || !title || duplicate || choosing;
  const safeName = title.replace(/[<>:"/\\|?*]/g, "-").replace(/^[. ]+|[. ]+$/g, "");
  const preview = /^(con\.|aux\.|nul\.|prn\.|com|lpt|con$|aux$|nul$|prn$)/i.test(safeName) ? "_" + safeName : safeName;
  async function select() {
    choose(true);
    fail(false);
    try {
      const next = await pickFolder(profile);
      if (next) setPicked(next);
    } catch { fail(true); }
    finally { choose(false); }
  }
  return <ProjectDialog title={project ? h.rename : s.add} busy={busy || choosing} close={close}>
    <form className="project-form" onSubmit={e => {
      e.preventDefault();
      if (!disabled) submit(title, instructions, picked?.token);
    }}>
      <label>{s.name}
        <input autoFocus required maxLength={100} value={name} onChange={e => setName(e.target.value)} />
      </label>
      {duplicate && <p role="alert">{s.duplicate}</p>}
      {!project && <label>{h.instructions}
        <textarea rows={4} value={instructions} onChange={e => setInstructions(e.target.value)} />
      </label>}
      {!project && <Files selection={selection} />}
      {!project && <details>
        <summary>{s.advanced}</summary>
        <p>{picked?.path ?? "~/Helmcode/Proyectos/" + (preview || s.name)}</p>
        <button type="button" className="btn btn-secondary" onClick={select}>{s.choose}</button>
        {picked && <button type="button" className="btn btn-ghost" onClick={() => setPicked(undefined)}>{s.auto}</button>}
      </details>}
      {(failed || error) && <p role="alert" className="inline-error">{failed ? s.folderError : error}</p>}
      <DialogFooter>
        <button className="btn btn-secondary" type="button" onClick={close}>{s.cancel}</button>
        <button className="btn btn-primary" disabled={disabled}>{project ? s.save : s.create}</button>
      </DialogFooter>
    </form>
  </ProjectDialog>;
}
