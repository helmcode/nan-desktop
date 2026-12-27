import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { useEscape } from "../escapeLayers";
import { useI18n, useT } from "../i18n";
import { IconArrowLeft, IconFile, IconFilm, IconGlobe, IconImage } from "../icons";
import { previewKind, type PreviewTarget } from "../preview/kind";
import { ProjectButton } from "../projects/ProjectButton";
import { messageFiles, messageImages } from "../projects/media";
import type { ChatMessageRow, ConversationView } from "../types";
import { videoList } from "../video/api";
import "./gallery.css";

const es = {
  title: "Galería", all: "Todo", image: "Imágenes", file: "Documentos", web: "Webs", video: "Vídeos",
  back: "Volver al chat", more: "Ver más", retry: "Volver a intentarlo", search: "Buscar por nombre o conversación",
  empty: "Aquí aparecerán los archivos que crees en tus conversaciones y tus vídeos de este equipo.",
  none: "No hay resultados para esta selección.", failed: "No se pudieron cargar algunos resultados.",
};
const en: typeof es = {
  title: "Gallery", all: "All", image: "Images", file: "Documents", web: "Websites", video: "Videos",
  back: "Back to chat", more: "Show more", retry: "Try again", search: "Search by name or conversation",
  empty: "Files you create in conversations and videos on this computer will appear here.",
  none: "No results match your selection.", failed: "Some results could not be loaded.",
};
export function useGalleryStrings() { return useI18n().locale === "es" ? es : en; }

const icons = { image: IconImage, file: IconFile, web: IconGlobe, video: IconFilm };
type Category = keyof typeof icons;
type Result = {
  id: string; title: string; date: number; source: string; category: Category;
} & ({ kind: "video" } | { kind: "file" | "image"; chat: number; target: PreviewTarget });
type Row = Pick<ChatMessageRow, "id" | "conversation_id" | "created_at" | "media_path" | "artifacts">;

async function files(profileId: string, chats: ConversationView[]): Promise<Result[]> {
  const sources = new Map(chats.map(chat => [chat.id, chat.title]));
  const rows = await invoke<Row[]>("gallery_list", { profileId });
  const results: Result[] = [];
  const latest = new Set<string>();
  for (const row of rows) {
    const chat = row.conversation_id;
    const source = sources.get(chat);
    if (source === undefined) continue;
    const common = { chat, source, date: Date.parse(row.created_at) || 0 };
    const message = { ...row, content: "" };
    for (const { id, title, path } of messageImages(message)) {
      results.push({ ...common, id, title, kind: "image", category: "image", target: { kind: "media", ref: path } });
    }
    for (const { id, title, path } of await messageFiles(message)) {
      // Rows arrive newest first. Show one card per live file in this chat.
      if (latest.has(id)) continue;
      latest.add(id);
      const target = { kind: "file" as const, ref: path };
      const type = previewKind(target);
      results.push({ ...common, id, title, target, kind: "file",
        category: type === "html" ? "web" : type === "image" ? "image" : "file" });
    }
  }
  return results;
}

async function videos(profileId: string): Promise<Result[]> {
  return (await videoList(profileId)).map(v => ({
    id: v.id, title: v.title, source: v.aspect, date: v.updated_ms, category: "video", kind: "video",
  }));
}

export function Gallery({ profileId, chats, onClose, onOpen, onVideo }: {
  profileId: string; chats: ConversationView[]; onClose: () => void;
  onOpen: (chat: number, target: PreviewTarget) => void; onVideo: (id: string) => void;
}) {
  const t = useGalleryStrings();
  const loading = useT().app.loading;
  const [results, setResults] = useState<Result[]>([]);
  const [status, setStatus] = useState<"loading" | "error" | "ready">("loading");
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<Category | "all">("all");
  const [limit, setLimit] = useState(36);
  const search = useRef<HTMLInputElement>(null);
  useEscape(true, event => {
    if (event.target instanceof HTMLInputElement && event.target !== search.current) return;
    event.preventDefault();
    if (query && event.target === search.current) {
      setQuery("");
      setLimit(36);
    } else {
      onClose();
    }
  });
  useEffect(() => {
    let current = true;
    setStatus("loading");
    void Promise.allSettled([files(profileId, chats), videos(profileId)]).then(parts => {
      if (!current) return;
      const all = parts.flatMap(part => part.status === "fulfilled" ? part.value : []);
      setResults(all.sort((a, b) => b.date - a.date));
      setStatus(parts.some(p => p.status === "rejected") ? "error" : "ready");
    });
    return () => { current = false; };
  }, [profileId, chats, attempt]);

  const items = useMemo(() => {
    const term = query.trim().toLowerCase();
    return results.filter(r => (category === "all" || category === r.category) &&
      (r.title + " " + r.source).toLowerCase().includes(term));
  }, [category, results, query]);

  return <section className="gallery" aria-label={t.title} aria-busy={status === "loading"}>
    <header>
      <button className="icon-btn" type="button" aria-label={t.back} title={t.back} onClick={onClose}><IconArrowLeft /></button>
      <h1>{t.title}</h1>
      <input ref={search} type="search" aria-label={t.search} placeholder={t.search} value={query}
        onChange={e => { setQuery(e.target.value); setLimit(36); }} />
    </header>
    <div className="gallery-filters">
      {(["all", "image", "file", "web", "video"] as const).map(key =>
        <button type="button" key={key} aria-pressed={category === key} className="btn btn-ghost btn-sm"
          onClick={() => { setCategory(key); setLimit(36); }}>{t[key]}</button>)}
    </div>
    {status === "loading" && !items.length && <p role="status">{loading}</p>}
    {status === "error" && <p role="alert">{t.failed} <button type="button" className="btn btn-ghost btn-sm"
      onClick={() => setAttempt(n => n + 1)}>{t.retry}</button></p>}
    {status === "ready" && !items.length && <p role="status">{results.length ? t.none : t.empty}</p>}
    <ul className="gallery-results">
      {items.slice(0, limit).map(item => {
        const Icon = icons[item.category];
        return <li key={item.kind + item.id}>
          <button type="button" className="gallery-open" onClick={() => item.kind === "video"
            ? onVideo(item.id) : onOpen(item.chat, item.target)}>
            <span className="gallery-thumbnail" data-type={item.kind === "file" ? previewKind(item.target) : item.category}>
              <Icon size={34} />
              {item.kind === "file" && <small aria-hidden="true">{item.title.match(/\.([a-z0-9]{1,6})$/i)?.[1]}</small>}
              {item.kind === "image" && <img loading="lazy" alt="" src={convertFileSrc(item.target.ref)}
                onError={e => { e.currentTarget.hidden = true; }} />}
            </span>
            <strong title={item.title}>{item.title}</strong>
            <span>{item.source}</span>
          </button>
          <ProjectButton kind={item.kind} id={item.id} />
        </li>;
      })}
    </ul>
    {items.length > limit && <button className="btn btn-ghost" type="button" onClick={() => setLimit(n => n + 36)}>{t.more}</button>}
  </section>;
}
