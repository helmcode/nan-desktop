import { projectScope } from "./workspace";
import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import { ENTERPRISE_PROFILE } from "../artifacts/artifacts";
import { mergeChanges, reserveGrowth, readProjects, writeProjects, type Project } from "./store";

type Props = {
  profileId: string | null;
  realm: string;
  orgId?: string;
  loading?: boolean;
  onRetry?: () => void;
  workspaceRevision?: number;
  onProjectsChanged?: (before: Project[], after: Project[]) => void;
  children: ReactNode;
};

type Library = {
  key: string;
  projects: Project[] | null;
  stage: (next: Project[], copying?: boolean) => ((commit: boolean) => boolean) | null;
  save: (next: Project[]) => boolean;
  loading: boolean;
  unverified: boolean;
  retry?: () => void;
};

const LibraryContext = createContext<Library | null>(null);
export const useProjectLibrary = () => useContext(LibraryContext);

export function ProjectProvider({ profileId, realm, orgId, loading, onRetry, workspaceRevision, onProjectsChanged, children }: Props) {
  // fetchAccess verifies the organization independently of sharing. Scope
  // changes must invalidate the visible projects in
  // the same render, without remounting the chat and losing its draft.
  const enterprise = profileId === ENTERPRISE_PROFILE;
  const waiting = enterprise && !!loading;
  const scope = waiting ? "" : projectScope(profileId, realm, orgId);
  const unverified = !waiting && !scope;
  const [revision, setRevision] = useState(0);
  const projects = useMemo(() => profileId && scope ? readProjects(profileId, scope) : null,
    [profileId, scope, revision, workspaceRevision]);
  const stage = useCallback((next: Project[], copying = false) => {
    if (!projects || !profileId || !scope) return null;
    const before = readProjects(profileId, scope);
    const after = before && mergeChanges(projects, next, before);
    if (!after || !before) return null;
    const release = copying ? reserveGrowth(profileId, scope, after) : undefined;
    if (release === null) return null;
    return (commit: boolean) => {
      try { release?.(); } catch { return false; }
      if (!commit) return true;
      const current = readProjects(profileId, scope);
      if (!current) return false;
      const final = mergeChanges(projects, next, current);
      if (!final || !writeProjects(profileId, scope, final)) return false;
      onProjectsChanged?.(current, final);
      setRevision(n => n + 1);
      return true;
    };
  }, [projects, profileId, scope, onProjectsChanged]);
  const save = useCallback((rows: Project[]) => stage(rows)?.(true) ?? false, [stage]);
  const value = useMemo(() => ({
    key: `${profileId}:${scope}`, projects, stage, save, loading: waiting, unverified, retry: onRetry,
  }), [profileId, scope, projects, stage, save, waiting, unverified, onRetry]);
  return <LibraryContext.Provider value={value}>{children}</LibraryContext.Provider>;
}
