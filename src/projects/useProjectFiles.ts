import { useEffect, useRef, useState } from "react";
import { listenFiles, pickFiles, syncFiles, targetDrops, type ProjectFile } from "./api";
import type { Project } from "./store";

export function useProjectFiles(profile: string, project: Project | undefined, edit: boolean,
  active: boolean, open: () => void) {
  const [files, set] = useState<ProjectFile[]>(() => project?.files ?? []);
  const [missing, mark] = useState<string[]>([]);
  const [error, fail] = useState(false);
  const [picking, setPicking] = useState(false);
  const [duplicate, warn] = useState(false);
  const latest = useRef({ project, edit, open });
  latest.current = { project, edit, open };
  function add(items: ProjectFile[] | null) {
    if (!items) { fail(true); return; }
    fail(false);
    set(prev => [...prev, ...items]);
  }
  useEffect(() => {
    if (!edit || !project?.files?.length) return;
    let live = true;
    void syncFiles(profile, project, []).then(names => { if (live) mark(names); })
      .catch(() => { if (live) mark(project.files?.map(f => f.name) ?? []); });
    return () => { live = false; };
  }, [profile, project, edit]);
  useEffect(() => {
    if (!active) return;
    const id = crypto.randomUUID();
    let live = true;
    const listen = listenFiles((key, items) => {
      if (!live || id !== key) return;
      if (!latest.current.edit) {
        set(latest.current.project?.files ?? []);
        latest.current.open();
      }
      add(items);
    });
    function update() {
      const rect = !edit && document.querySelector(".home-box")?.getBoundingClientRect();
      const composer = rect ? [rect.left, rect.top, rect.right, rect.bottom].map(v => v * (/Mac/i.test(navigator.userAgent) ? 1 : window.devicePixelRatio)) : undefined;
      void targetDrops({ profile, id, composer }).catch(() => {});
    }
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    const box = document.querySelector(".home-box");
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(update) : null;
    if (box) observer?.observe(box);
    return () => {
      live = false;
      void listen.then(stop => stop()).catch(() => {});
      observer?.disconnect();
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
      void targetDrops(null).catch(() => {});
    };
  }, [profile, edit, active]);
  function reset() { set(project?.files ?? []); fail(false); warn(false); mark([]); }
  async function pick() {
    setPicking(true);
    try { add(await pickFiles(profile)); }
    catch { fail(true); }
    finally { setPicking(false); }
  }
  const collision = new Set(files.map(item => item.name)).size !== files.length;
  return { files, missing, error, duplicate: duplicate || collision, picking, pick, reset, warn,
    remove: (index: number) => { set(prev => prev.filter((_,i) => i !== index)); warn(false); },
    tokens: files.flatMap(file => file.token ? [file.token] : []),
    saved: files.map(({name, size}) => ({ name, size })),
  };
}
