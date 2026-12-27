import { projectScope } from "./workspace";
import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import { ENTERPRISE_PROFILE } from "../artifacts/artifacts";
import type { ChatMessageRow } from "../types";
import { messageImages } from "./media";
import { readProjects, writeProjects, type Project } from "./store";

type Props = {
  profileId: string | null;
  realm: string;
  orgId?: string;
  loading?: boolean;
  onRetry?: () => void;
  messages?: ChatMessageRow[];
  workspaceRevision?: number;
  onProjectsChanged?: (before: Project[], after: Project[]) => void;
  children: ReactNode;
};

type Library = {
  key: string;
  projects: Project[] | null;
  save: (next: Project[]) => boolean;
  loading: boolean;
  unverified: boolean;
  retry?: () => void;
  byItem: Map<string, Project[]>;
};

const LibraryContext = createContext<Library | null>(null);
export const ChatFilesContext = createContext<ReadonlyMap<string, ChatMessageRow>>(new Map());
export const ChatMediaContext = createContext<ReadonlyMap<string, string>>(new Map());
export const useProjectLibrary = () => useContext(LibraryContext);

export function ProjectProvider({ profileId, realm, orgId, loading, onRetry, messages = [], workspaceRevision, onProjectsChanged, children }: Props) {
  // fetchAccess verifies the organization independently of sharing. Scope
  // changes must invalidate both the visible links and any open picker in
  // the same render, without remounting the chat and losing its draft.
  const enterprise = profileId === ENTERPRISE_PROFILE;
  const waiting = enterprise && !!loading;
  const scope = waiting ? "" : projectScope(profileId, realm, orgId);
  const unverified = !waiting && !scope;
  const [revision, setRevision] = useState(0);
  const projects = useMemo(() => profileId && scope ? readProjects(profileId, scope) : null,
    [profileId, scope, revision, workspaceRevision]);
  const save = useCallback((next: Project[]) => {
    if (!projects || !profileId || !scope || !writeProjects(profileId, scope, next)) return false;
    onProjectsChanged?.(projects, next);
    setRevision(n => n + 1);
    return true;
  }, [projects, profileId, scope, onProjectsChanged]);
  const byItem = useMemo(() => {
    const index = new Map<string, Project[]>();
    for (const project of projects ?? []) {
      for (const link of project.links) {
        const key = link.kind + ":" + link.id;
        const list = index.get(key);
        if (list) list.push(project);
        else index.set(key, [project]);
      }
    }
    return index;
  }, [projects]);
  const imageIds = useMemo(() => {
    const ids = new Map<string, string>();
    for (const row of messages) {
      for (const image of messageImages(row)) ids.set(image.path, image.id);
    }
    return ids;
  }, [messages]);
  const files = useMemo(() => {
    const rows = new Map<string, ChatMessageRow>();
    for (const row of messages) {
      for (const item of row.artifacts ?? []) if (item.kind === "file") rows.set(item.path, row);
    }
    return rows;
  }, [messages]);
  const value = useMemo(() => ({
    key: `${profileId}:${scope}`, projects, save, loading: waiting, unverified, retry: onRetry, byItem,
  }), [profileId, scope, projects, save, waiting, unverified, onRetry, byItem]);
  return <LibraryContext.Provider value={value}>
    <ChatFilesContext.Provider value={files}>
      <ChatMediaContext.Provider value={imageIds}>{children}</ChatMediaContext.Provider>
    </ChatFilesContext.Provider>
  </LibraryContext.Provider>;
}
