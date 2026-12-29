import { useId, useRef, useState } from "react";
import { Dialog, DialogClose, DialogContent, DialogTitle, DialogTrigger } from "../components/ui/dialog";
import { IconSearch, IconX } from "../icons";
import type { ConversationView } from "../types";
import { useT } from "../i18n";
import "./search.css";

interface Props {
  chats: ConversationView[];
  select: (id: number) => void;
  collapsed: boolean;
}

export function ChatSearch({ chats, select, collapsed }: Props) {
  const s = useT().sidebar;
  const [open, setOpen] = useState(false);
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild>
      <button type="button" className="sidebar-link" aria-label={s.search} title={collapsed ? s.search : undefined}>
        <IconSearch size={16} /><span className="sidebar-label">{s.search}</span>
      </button>
    </DialogTrigger>
    {open && <Results chats={chats} close={() => setOpen(false)} select={select} />}
  </Dialog>;
}

function Results({ chats, select, close }: Omit<Props, "collapsed"> & { close: () => void }) {
  const s = useT().sidebar;
  const [query, change] = useState("");
  const [index, highlight] = useState(0);
  const list = useId();
  const results = useRef<HTMLDivElement>(null);
  const term = query.trim().toLocaleLowerCase();
  const matches = chats.filter(chat => (chat.title || s.newChat).toLocaleLowerCase().includes(term));
  const active = Math.min(index, matches.length - 1);
  const choose = (id: number) => { close(); select(id); };
  return <DialogContent className="chat-search" dismiss={close}>
    <DialogTitle className="visually-hidden">{s.find}</DialogTitle>
    <div className="search-bar">
      <IconSearch />
      <input type="search" autoFocus aria-label={s.find} placeholder={s.find} value={query}
        aria-controls={list} aria-activedescendant={active >= 0 ? list + active : undefined}
        onChange={e => { change(e.target.value); highlight(0); if (results.current) results.current.scrollTop = 0; }}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing || !matches.length) return;
          if (e.key === "Enter") { e.preventDefault(); choose(matches[active].id); }
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
          e.preventDefault();
          const next = (active + (e.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length;
          highlight(next);
          results.current?.children[next]?.scrollIntoView?.({ block: "nearest" });
        }} />
      <DialogClose className="icon-btn" aria-label={s.closeSearch}><IconX /></DialogClose>
    </div>
    <div className="search-heading">{term ? s.conversations : s.recents}</div>
    <div ref={results} role="listbox" id={list} aria-label={s.conversations}>
      {matches.map((chat, i) => <button key={chat.id} type="button" role="option" tabIndex={-1}
        id={list + i} aria-selected={active === i} onMouseMove={() => highlight(i)}
        onClick={() => choose(chat.id)}>
        <span className="conv-title">{chat.title || s.newChat}</span>
        {active === i && <span aria-hidden="true">↵</span>}
      </button>)}
    </div>
    {!matches.length && <p role="status">{term ? s.noMatches : s.empty}</p>}
  </DialogContent>;
}
