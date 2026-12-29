import { useState } from "react";
import { useProjectLibrary } from "./ProjectProvider";
import { ProjectDialog } from "./ProjectDialog";
import { useProjectStrings } from "./strings";
import type { Project } from "./store";

export function MoveChat({ id, close, moved }: {
  id: number; close: () => void; moved: (id: number, project: Project) => void;
}) {
  const library = useProjectLibrary();
  const s = useProjectStrings();
  const [failed, fail] = useState(false);
  const rows = library?.projects;
  const move = (target: Project) => {
    if (!rows || !library) return;
    const updated = rows.map(row => {
      if (row === target) return { ...row, lastUsed: Date.now(), conversationIds: [...new Set([...row.conversationIds, id])] };
      if (!row.conversationIds.includes(id)) return row;
      return { ...row, conversationIds: row.conversationIds.filter(chat => chat !== id) };
    });
    if (!library.save(updated)) return fail(true);
    moved(id, target);
    close();
  };
  return <ProjectDialog title={s.move} busy={false} close={close}>
    <div className="project-form">
      {!rows && <p role="status">{library?.loading ? s.loading : library?.unverified ? s.orgError : s.readError}</p>}
      {rows?.length === 0 && <p>{s.empty}</p>}
      {rows?.map(project => <button key={project.id} className="btn btn-secondary"
        onClick={() => move(project)}>{project.title}</button>)}
      {failed && <p role="alert">{s.saveError}</p>}
      <div className="modal-actions"><button className="btn btn-ghost" onClick={close}>{s.cancel}</button></div>
    </div>
  </ProjectDialog>;
}
