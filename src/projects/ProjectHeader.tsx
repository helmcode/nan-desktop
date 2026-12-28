import { IconArrowLeft, IconPanel } from "../icons";
import type { ConversationView } from "../types";
import { Dialog } from "../plugins/Dialog";
import { useProjectStrings } from "./strings";
import { useHomeStrings } from "./homeStrings";
import type { useProjectWorkspace } from "./useProjectWorkspace";

export function ProjectHeader({ space, chat, back }: {
  space: ReturnType<typeof useProjectWorkspace>; chat?: ConversationView; back: (id: string) => void;
}) {
  const s = useProjectStrings();
  const h = useHomeStrings();
  const project = space.project;
  if (!project) return space.ambiguous.length && chat ? <Dialog title={h.choose} busy={false}
    onClose={() => back(space.ambiguous[0].id)}>
    {space.ambiguous.map(row => <button className="btn" key={row.id}
      onClick={() => { space.open(chat.id, row); space.touch(row.id); }}>{row.title}</button>)}
  </Dialog> : null;
  return <div className="chat-project">
    <button className="btn btn-ghost" aria-label={s.project + " · " + project.title} onClick={() => back(project.id)}>
      <IconArrowLeft size={15} />{project.title}
    </button>
    <strong>{chat?.title}</strong>
    <button className="icon-btn" aria-label={h.resources} onClick={() => back(project.id)}><IconPanel size={16} /></button>
  </div>;
}
