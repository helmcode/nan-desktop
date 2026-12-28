import { useState } from "react";
import { useI18n } from "../i18n";
import { pickFolder, prepareFolder, type Pick } from "./api";
import { useProjectStrings } from "./strings";
import type { Project } from "./store";
import { ProjectDialog } from "./ProjectDialog";

export function ChangeFolder({ profile, project, current, saving, error, close, save }: {
  profile: string; project: Project; current?: string; saving: boolean; error: string;
  close: () => void; save: (project: Project) => Promise<void>;
}) {
  const es = useI18n().locale === "es";
  const s = useProjectStrings();
  const [picked, set] = useState<Pick>();
  const [working, wait] = useState(false);
  const [failed, fail] = useState(false);
  const n = project.files?.length ?? 0;
  const title = es ? "Cambiar carpeta" : "Change folder";
  async function run(confirm: boolean) {
    wait(true);
    fail(false);
    try {
      if (!confirm) {
        const next = await pickFolder(profile);
        if (next) set(next.path === current ? undefined : next);
      } else if (picked) {
        const folder = await prepareFolder(profile, project.title, picked.token);
        if (project.folderGrantId === folder.id) return close();
        await save({ ...project, folderGrantId: folder.id, files: [] });
      }
    } catch { fail(true); }
    finally { wait(false); }
  }
  return <ProjectDialog title={title} busy={saving || working} close={close}>
    <p>{es ? "Carpeta actual" : "Current folder"}</p>
    <p>{current ?? s.unavailableFolder}</p>
    <button className="btn btn-secondary" onClick={() => run(false)}>{s.choose}</button>
    {picked && <>
      <p>{es ? "Nueva carpeta" : "New folder"}</p>
      <p>{picked.path}</p>
      {n > 0 && <div role="status" className="folder-warning">
        <strong>{es ? "Los archivos adjuntos dejarán de estar disponibles en el proyecto." :
          "Attachments will no longer be available in the project."}</strong>
        <p>{es ? n === 1 ? "El archivo seguirá en la carpeta anterior. No se moverá ni se borrará." :
          "Los " + n + " archivos seguirán en la carpeta anterior. No se moverán ni se borrarán." :
          s.fileCount(n) + " will stay in the previous folder. Nothing will be moved or deleted."}</p>
      </div>}
    </>}
    {(failed || error) && <p role="alert">{failed ? s.folderError : error}</p>}
    <div className="modal-actions">
      <button className="btn btn-secondary" onClick={close}>{s.cancel}</button>
      <button className="btn btn-primary" disabled={!picked || working || saving} onClick={() => run(true)}>{title}</button>
    </div>
  </ProjectDialog>;
}
