// The project that a plugin goes to: only one with a folder can be picked.

import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem } from "../components/ui/select";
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
      <div className="artifact-field">
        <span className="artifact-label">{d.pick}</span>
        <Select value={project} onValueChange={onChange}>
          <SelectTrigger aria-label={d.pick}><SelectValue placeholder={d.choose} /></SelectTrigger>
          <SelectContent>
            {projects.map((one) => (
              <SelectItem key={one.id} value={one.id} disabled={!one.folderGrantId}>
                {one.folderGrantId ? one.title : `${one.title} · ${d.noFolder}`}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <p className="skill-hint">{d.shared}</p>
    </>
  );
}

/** The one that is picked at first, or none. */
export function firstWithFolder(projects: readonly Project[]): string {
  return projects.find((project) => project.folderGrantId)?.id ?? "";
}
