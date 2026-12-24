// The project that a plugin goes to: only one with a folder can be picked.

import type { Project } from "../projects/store";
import { usePluginStrings } from "./strings";

export function ProjectPicker({
  project,
  projects,
  onChange,
}: {
  /** Empty until one is picked. */
  project: string;
  projects: readonly Project[];
  onChange: (project: string) => void;
}) {
  const d = usePluginStrings().destination;
  return (
    <>
      <label className="artifact-field">
        <span className="artifact-label">{d.pick}</span>
        <select className="text-input" value={project} onChange={(e) => onChange(e.target.value)}>
          {project === "" && <option value="">{d.choose}</option>}
          {projects.map((one) => (
            <option key={one.id} value={one.id} disabled={!one.folderGrantId}>
              {one.folderGrantId ? one.title : `${one.title} · ${d.noFolder}`}
            </option>
          ))}
        </select>
      </label>
      <p className="skill-hint">{d.shared}</p>
    </>
  );
}

/** The one that is picked at first, or none. */
export function firstWithFolder(projects: readonly Project[]): string {
  return projects.find((project) => project.folderGrantId)?.id ?? "";
}
