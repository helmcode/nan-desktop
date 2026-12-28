// Which projects are on screen, for the core to keep their connectors
// running. A chat and the page of another project can be at the same time.

import { useEffect } from "react";
import type { Project } from "../projects/store";
import { showProjects } from "./api";

/** How many screens show each project. */
const shown = new Map<string, number>();
let last: Promise<void> = Promise.resolve();
let waiting = false;

/** Tell the core what is on screen, one call after another. */
export function tellShown(): void {
  if (waiting) return;
  waiting = true;
  last = last
    .then(() => {
      waiting = false;
      return showProjects([...shown.keys()]);
    })
    // The connectors that could not start say so in the plugin.
    .catch(() => undefined);
}

/** `project` is on screen while the component is. Without a folder it has no
 *  plugins. */
export function useOnScreen(project: Project | null): void {
  const id = project?.folderGrantId ? project.id : null;
  const folder = project?.folderGrantId;
  useEffect(() => {
    if (id === null) return;
    shown.set(id, (shown.get(id) ?? 0) + 1);
    tellShown();
    window.addEventListener("focus", tellShown);
    return () => {
      window.removeEventListener("focus", tellShown);
      const left = (shown.get(id) ?? 1) - 1;
      if (left > 0) shown.set(id, left);
      else shown.delete(id);
      tellShown();
    };
  }, [id, folder]);
}
