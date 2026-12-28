import { IconFile, IconX } from "../icons";
import { useI18n } from "../i18n";
import type { useProjectFiles } from "./useProjectFiles";

export type FileSelection = ReturnType<typeof useProjectFiles>;
export function Files({ selection }: { selection: FileSelection }) {
  const es = useI18n().locale === "es";
  const { files, missing, picking, pick, remove, error, duplicate } = selection;
  return <div className="project-files">
    <div>{es ? "Arrastra archivos aquí" : "Drop files here"}
      <button type="button" className="btn btn-secondary" disabled={picking} onClick={pick}>
        {es ? "Elegir archivos" : "Choose files"}
      </button>
    </div>
    {error && <p role="alert">{es ? "No se pudo leer la selección." : "Could not read the selection."}</p>}
    {duplicate && <p role="alert">{es ? "Ya existe un archivo con ese nombre. Cámbialo antes de copiar." :
      "A file with that name already exists. Rename it before copying."}</p>}
    <ul>{files.map((file, i) => <li key={file.token ?? file.name}>
      <IconFile size={16} /><span>{file.name}</span>
      <small>{missing.includes(file.name) && !file.token ? (es ? "No disponible" : "Unavailable")
        : file.size < 1024 ? file.size + " B" : Math.ceil(file.size / 1024) + " KB"}</small>
      <button type="button" className="icon-btn" aria-label={(es ? "Quitar " : "Remove ") + file.name}
        onClick={() => remove(i)}><IconX size={14} /></button>
    </li>)}</ul>
    {files.length > 0 && <small>{es ? "Quitar un archivo de la lista lo conserva en disco." :
      "Removing a file from this list keeps it on disk."}</small>}
  </div>;
}
