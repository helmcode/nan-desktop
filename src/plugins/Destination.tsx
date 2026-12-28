// Where a new plugin is installed: in the whole app or in a project that
// has a folder.

import type { Project } from "../projects/store";
import { firstWithFolder, ProjectPicker } from "./ProjectPicker";
import { usePluginStrings } from "./strings";

/** `project` is empty until one is picked. */
export type Target = { kind: "app" } | { kind: "project"; project: string };

export function Destination({
  target,
  projects,
  onChange,
}: {
  target: Target;
  projects: readonly Project[];
  onChange: (target: Target) => void;
}) {
  const d = usePluginStrings().destination;
  const option = (kind: Target["kind"], title: string, hint: string, disabled: boolean) => (
    <label className="plugin-option">
      <input
        type="radio"
        name="plugin-destination"
        checked={target.kind === kind}
        disabled={disabled}
        onChange={() => onChange(kind === "app" ? { kind } : { kind, project: firstWithFolder(projects) })}
      />
      <span className="plugin-text">
        <strong>{title}</strong>
        <span className="skill-hint">{hint}</span>
      </span>
    </label>
  );
  const none = projects.length === 0;
  return (
    <fieldset className="plugin-destination">
      <legend>{d.title}</legend>
      {option("app", d.app, d.appHint, false)}
      {option("project", d.project, none ? d.noProjects : d.projectHint, none)}
      {target.kind === "project" && (
        <ProjectPicker
          project={target.project}
          projects={projects}
          onChange={(project) => onChange({ kind: "project", project })}
        />
      )}
    </fieldset>
  );
}
