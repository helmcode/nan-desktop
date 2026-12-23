// Where a new plugin is installed: in the whole app or in a project that
// has a folder.

import type { Project } from "../projects/store";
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
  const first = projects.find((project) => project.folderGrantId)?.id ?? "";
  const option = (kind: Target["kind"], title: string, hint: string, disabled: boolean) => (
    <label className="plugin-option">
      <input
        type="radio"
        name="plugin-destination"
        checked={target.kind === kind}
        disabled={disabled}
        onChange={() => onChange(kind === "app" ? { kind } : { kind, project: first })}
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
        <>
          <label className="artifact-field">
            <span className="artifact-label">{d.pick}</span>
            <select
              className="text-input"
              value={target.project}
              onChange={(e) => onChange({ kind: "project", project: e.target.value })}
            >
              {target.project === "" && <option value="">{d.choose}</option>}
              {projects.map((project) => (
                <option key={project.id} value={project.id} disabled={!project.folderGrantId}>
                  {project.folderGrantId ? project.title : `${project.title} · ${d.noFolder}`}
                </option>
              ))}
            </select>
          </label>
          <p className="skill-hint">{d.shared}</p>
        </>
      )}
    </fieldset>
  );
}
