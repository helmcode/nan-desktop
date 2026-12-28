import { useMemo, useState, useLayoutEffect, useRef, useEffect } from "react";
import { readProjects, writeProjects, type Project } from "./store";
import { projectScope, activeProject, effectiveFolders, markProject, type Choices } from "./workspace";
import { resolveFolder, bindFolder, createChat } from "./api";

function readChoices(key: string): Choices {
  try {
    const data = JSON.parse(localStorage.getItem(key) ?? "{}");
    return data && typeof data === "object" ? data : {};
  } catch { return {}; }
}

export function useProjectWorkspace(profile: string | null, realm: string, org: string | undefined,
  chat: number | null, reportError: () => void) {
  const scope = projectScope(profile, realm, org);
  const key = "helmcode.projectContext.v1:" + profile + ":" + scope;
  const [revision, setRevision] = useState(0);
  const [state, setState] = useState(() => ({key, choices: readChoices(key)}));
  const choices = state.key === key ? state.choices : readChoices(key);
  const rows = useMemo(() => profile && scope ? readProjects(profile, scope) ?? [] : [], [profile, scope, revision]);
  const project = activeProject(rows, chat, choices);

  const live = useRef("");
  const latest = useRef(choices);
  const error = useRef(reportError);
  useLayoutEffect(() => {
    live.current = key;
    latest.current = choices;
    error.current = reportError;
    return () => { live.current = ""; };
  });
  const [checked, setChecked] = useState("");
  const [verified, setVerified] = useState("");
  const id = project?.id;
  const grant = project?.folderGrantId;
  const token = JSON.stringify([key, id, grant, chat]);
  useEffect(() => {
    let current = true;
    setVerified("");
    setChecked("");
    if (profile && id && grant) {
      void resolveFolder(profile, id).then(value => {
        if (current) setChecked(token);
        if (current && value === grant) setVerified(token);
      }).catch(() => { if (current) { setChecked(token); error.current(); } });
    }
    return () => { current = false; };
  }, [profile, id, grant, token]);

  function remember(next: Choices) {
    if (live.current !== key) return;
    latest.current = next;
    setState({key, choices: next});
    try { localStorage.setItem(key, JSON.stringify(next)); } catch { reportError(); }
  }

  function changed(before: Project[], after: Project[]) {
    if (live.current !== key) return;
    const choices = latest.current;
    setRevision(n => n + 1);
    if (!profile || !scope) return;
    const kept: Choices = {};
    for (const id of Object.keys(choices).map(Number)) {
      const next = activeProject(after, id, choices);
      if (next && next.id === choices[id].id) {
        const previous = before.find(row => row.id === next.id);
        kept[id] = previous?.folderGrantId !== next.folderGrantId ? { id: next.id, enabled: true } : choices[id];
      }
    }
    remember(kept);
  }

  function touch(id?: string) {
    if (!id || !profile || !scope || live.current !== key) return;
    const current = readProjects(profile, scope);
    if (!current) return;
    const next = current.map(row => row.id === id ? { ...row, lastUsed: Date.now() } : row);
    if (writeProjects(profile, scope, next)) setRevision(n => n + 1);
    else reportError();
  }

  function visitChat(id: number) {
    const target = activeProject(rows, id, latest.current);
    if (target) touch(target.id);
  }

  function open(id: number, target: Project) {
    remember(markProject(latest.current, id, target));
  }

  const retry = useRef<{key: string; project: string; id: number} | null>(null);
  async function start(target: Project, select: (id: number) => void, currentPage = () => true) {
    if (!profile || !scope) return;
    try {
      const previous = retry.current;
      const id = previous?.key === key && previous.project === target.id ? previous.id : await createChat(profile);
      if (live.current !== key) return;
      const current = readProjects(profile, scope);
      if (!current?.some(p => p.id === target.id)) return reportError();
      const next = current.map(p => p.id !== target.id ? p : {
        ...p, lastUsed: Date.now(), conversationIds: [...new Set([...p.conversationIds, id])],
      });
      retry.current = {key, project: target.id, id};
      if (!currentPage()) return;
      if (!writeProjects(profile, scope, next)) return reportError();
      retry.current = null;
      setRevision(n => n + 1);
      open(id, target);
      select(id);
    } catch { if (live.current === key) reportError(); }
  }

  function manual(ids: string[]) {
    const grant = project?.folderGrantId;
    if (verified !== token || !grant || !project || chat === null) return ids;
    remember(markProject(choices, chat, project, ids.includes(grant)));
    return ids.filter(id => id !== grant);
  }

  const bind = (id: string, grant: string | null) => profile && scope
    ? bindFolder(profile, id, grant) : Promise.reject(new Error("No active account"));
  const unavailable = !!grant && checked === token && verified !== token;
  const ambiguous = chat && !project ? rows.filter(row => row.conversationIds.includes(chat)) : [];
  return { project, unavailable, ambiguous, profile: profile ?? "", scope: key, resolved: checked === token, rows, touch, visitChat, bind, revision, changed, open, start, manual,
    folders: (ids: string[]) => effectiveFolders(ids, verified === token ? project : undefined, chat === null ? undefined : choices[chat]) };
}
