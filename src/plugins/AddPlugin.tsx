import { useOutsideClose } from "../intelligence/useOutsideClose";
import { useRef, useState } from "react";
import { useEscape } from "../escapeLayers";
import { IconPlus } from "../icons";
import type { Project } from "../projects/store";
import type { PluginRoute } from "./PluginScreen";
import { usePluginStrings } from "./strings";

export function AddPlugin({ project, onRoute }: { project: Project; onRoute: (route: PluginRoute) => void }) {
  const p = usePluginStrings();
  const [open, toggle] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useOutsideClose(open, root, () => toggle(false));
  useEscape(open, e => {
    e.preventDefault();
    toggle(false);
    root.current?.querySelector("button")?.focus();
  });
  return <div ref={root} className="project-custom" onBlur={e => {
    if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) toggle(false);
  }}>
    <button className="btn btn-secondary btn-sm" aria-expanded={open} disabled={!project.folderGrantId}
      onClick={() => toggle(!open)}><IconPlus size={14} />{p.project.add}</button>
    {open && <div>
      <button className="ws-menu-item" onClick={() => onRoute({ kind: "create", project: project.id })}>{p.project.scratch}</button>
      <button className="ws-menu-item" onClick={() => onRoute({ kind: "import", project: project.id })}>{p.import.title}</button>
    </div>}
  </div>;
}
