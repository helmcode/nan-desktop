import { useState } from "react";
import type { ConversationView } from "../types";
import { useEscape } from "../escapeLayers";
import { useI18n } from "../i18n";
import { IconPencil } from "../icons";
import { renameChat } from "./api";
import { useHomeStrings } from "./homeStrings";

function relative(value: string, locale: string) {
  const minutes = Math.floor((Date.parse(value) - Date.now()) / 60000);
  if (!Number.isFinite(minutes)) return "";
  const time = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (minutes > -60) return time.format(minutes, "minute");
  if (minutes > -1440) return time.format(Math.ceil(minutes / 60), "hour");
  return time.format(Math.floor(minutes / 1440), "day");
}

export function History({ chats, open, refresh }: {
  chats: ConversationView[]; open: (id: number) => void; refresh?: () => void;
}) {
  const s = useHomeStrings();
  const { t, locale } = useI18n();
  const [query, search] = useState("");
  const [edit, setEdit] = useState<number>();
  const [failed, fail] = useState(false);
  useEscape(edit !== undefined, e => { e.preventDefault(); setEdit(undefined); });
  if (!chats.length) return <div className="home-empty">
    <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden>
      <path d="M5 17a9 9 0 1 1 7 4H3z" />
    </svg>
    <p>{s.empty}</p>
  </div>;
  const rows = chats.filter(c => c.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()))
    .sort((a,b) => Date.parse(b.updated_at) - Date.parse(a.updated_at));
  return <section className="home-history">
    <header><h2>{s.history}</h2><input type="search" aria-label={s.search} placeholder={s.search}
      value={query} onChange={e => search(e.target.value)} /></header>
    {failed && <p role="alert">{t.sidebar.renameFailed}</p>}
    {!rows.length && <p role="status">{s.none}</p>}
    {rows.map(c => <div key={c.id} className="home-chat">
      {edit === c.id ? <form onSubmit={async e => {
        e.preventDefault();
        const title = String(new FormData(e.currentTarget).get("title")).trim();
        if (!title) return;
        try { await renameChat(c.id, title); refresh?.(); setEdit(undefined); fail(false); }
        catch { fail(true); }
      }}>
        <input autoFocus aria-label={t.sidebar.renameLabel(c.title)} name="title" defaultValue={c.title} maxLength={100}
          onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); setEdit(undefined); } }} />
      </form> : <button className="home-chat-link" onClick={() => open(c.id)}>{c.title || t.sidebar.newChat}</button>}
      <time title={c.updated_at}>{relative(c.updated_at, locale)}</time>
      <details className="home-menu">
        <summary aria-label={t.sidebar.renameLabel(c.title)}>•••</summary>
        <div><button onClick={e => { e.currentTarget.closest("details")?.removeAttribute("open"); setEdit(c.id); }}>
          <IconPencil size={14} />{s.rename}
        </button></div>
      </details>
    </div>)}
  </section>;
}
