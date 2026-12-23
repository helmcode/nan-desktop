// The plugins of the app and of its projects, kept up to date.

import { useMemo } from "react";
import type { Project } from "../projects/store";
import { listPlugins, pluginsInProjects } from "./api";
import type { Installed } from "./types";
import { useFresh, type Fresh } from "./useFresh";

export function usePlugins(projects: readonly Project[]): Fresh<Installed> {
  const wanted = JSON.stringify(projects.filter((project) => project.folderGrantId).map((project) => project.id));
  const read = useMemo(
    () => async (): Promise<Installed> => {
      const ids: string[] = JSON.parse(wanted);
      const [app, inProjects] = await Promise.all([listPlugins(), ids.length > 0 ? pluginsInProjects(ids) : []]);
      return { ...app, projects: inProjects };
    },
    [wanted],
  );
  return useFresh(read);
}
