import { projectScope } from "./workspace";
import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import { ENTERPRISE_PROFILE } from "../artifacts/artifacts";
import { readProjects, writeProjects, type Project } from "./store";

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
  save: (next: Project[]) => boolean;
  loading: boolean;
  unverified: boolean;
  retry?: () => void;
};

const LibraryContext = createContext<Library | null>(null);
export const useProjectLibrary = () => useContext(LibraryContext);

export function ProjectProvider({ profileId, realm, orgId, loading, onRetry, workspaceRevision, onProjectsChanged, children }: Props) {
  // fetchAccess verifies the organization independently of sharing. Scope
  // changes must invalidate both the visible projects in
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
  const value = useMemo(() => ({
    key: `${profileId}:${scope}`, projects, save, loading: waiting, unverified, retry: onRetry,
  }), [profileId, scope, projects, save, waiting, unverified, onRetry]);
  return <LibraryContext.Provider value={value}>{children}</LibraryContext.Provider>;
}
