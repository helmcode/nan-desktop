// The plugins of the app and of its projects, kept up to date.

import { useMemo } from "react";
import type { Project } from "../projects/store";
import { listPlugins, pluginsInProjects } from "./api";
import type { Installed } from "./types";
import { useFresh, type Fresh } from "./useFresh";

/** The folder of each project, by the project's id. */
type Folders = Partial<Record<string, string>>;

export interface Plugins extends Fresh<Installed> {
  /** Whether the read of every project's current folder has ended. */
  complete: boolean;
}

/** With null, nothing is read. */
export function usePlugins(projects: readonly Project[] | null): Plugins {
  const wanted =
    projects &&
    JSON.stringify(Object.fromEntries(projects.flatMap((one) => (one.folderGrantId ? [[one.id, one.folderGrantId]] : []))));
  const read = useMemo(() => {
    if (wanted === null) return null;
    return async (): Promise<{ installed: Installed; folders: Folders }> => {
      const folders: Folders = JSON.parse(wanted);
      const ids = Object.keys(folders);
      const [app, inProjects] = await Promise.all([listPlugins(), ids.length > 0 ? pluginsInProjects(ids) : []]);
      return { installed: { ...app, projects: inProjects }, folders };
    };
  }, [wanted]);
  const { value, failed, refresh } = useFresh(read);
  // Until the next read ends, without those of the folder that a project had.
  const current = useMemo(() => {
    if (!value || wanted === null) return { value: null, complete: false };
    const now: Folders = JSON.parse(wanted);
    const { installed, folders } = value;
    const isRead = (project: string) => folders[project] === now[project];
    return {
      value: { ...installed, projects: installed.projects.filter(({ project }) => isRead(project)) },
      complete: Object.keys(now).every(isRead),
    };
  }, [value, wanted]);
  return { ...current, failed, refresh };
}
