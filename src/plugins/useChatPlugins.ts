// The plugins of the open chat, kept up to date.

import { useMemo } from "react";
import type { Project } from "../projects/store";
import { chatPlugins, type ChatPlugins } from "./chat";
import { usePlugins } from "./usePlugins";

export interface InChat extends ChatPlugins {
  /** The title of the chat's project, if it is in one. */
  projectTitle: string | null;
  /** "loading" until those of the app and of the folder in use are read: one
   *  of the project can replace one of the app. While they cannot be read
   *  there are none: they may have changed. */
  state: "loading" | "failed" | "ready";
  refresh: () => Promise<void>;
}

const NOTHING = { plugins: [], unreadable: [], failed: [], migrated: false, projects: [] };

/** While not `on`, nothing is read. `usesFolder` says whether the chat has the
 *  folder of its project selected. */
export function useChatPlugins(on: boolean, project: Project | null, usesFolder: boolean): InChat {
  const read = usePlugins(useMemo(() => (on ? (project ? [project] : []) : null), [on, project]));
  const { failed, refresh } = read;
  const value = read.complete || !usesFolder ? read.value : null;
  const id = project?.id ?? null;
  const title = project?.title ?? null;
  return useMemo(
    () => ({
      ...chatPlugins((!failed && value) || NOTHING, id, usesFolder),
      projectTitle: title,
      state: failed ? "failed" : value ? "ready" : "loading",
      refresh,
    }),
    [value, failed, id, usesFolder, title, refresh],
  );
}
