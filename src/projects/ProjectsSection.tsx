import { useState } from "react";
import { IconChevronDown, IconFolder, IconPlus } from "../icons";
import { useProjectLibrary } from "./ProjectProvider";
import { useProjectStrings } from "./strings";

export function ProjectsSection({ current, visit }: { current?: string; visit: (id?: string) => void }) {
  const s = useProjectStrings();
  const library = useProjectLibrary();
  const [open, setOpen] = useState(true);
  const [all, expand] = useState(false);
  const projects = library?.projects;
  return <>
    <div className="projects-heading">
      <button className={open ? "sidebar-section-heading" : "sidebar-section-heading folded"}
        aria-expanded={!!projects && open} onClick={() => projects ? setOpen(!open) : visit()}>
        {s.title}<IconChevronDown size={13} />
      </button>
      {projects && <button className="icon-btn" aria-label={s.add} title={s.add} onClick={() => visit("")}>
        <IconPlus size={16} />
      </button>}
    </div>
    {open && projects?.slice(0, all ? undefined : 5).map(p =>
      <div className={current === p.id ? "conv-item active" : "conv-item"} key={p.id}>
        <button className="conv-main" aria-current={current === p.id ? "page" : undefined}
          onClick={() => visit(p.id)} title={p.title}>
          <IconFolder size={15} /><span className="conv-title">{p.title}</span>
        </button>
      </div>)}
    {open && projects && projects.length > 5 &&
      <button className="sidebar-section-heading" aria-expanded={all} onClick={() => expand(!all)}>
        {all ? s.less : "Show More"}
      </button>}
  </>;
}
