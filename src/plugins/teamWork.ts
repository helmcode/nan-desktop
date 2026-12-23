// The changes to the plugins of the team: which ones are under way and why the
// last one of each failed. The same plugin can be in several lists and in its
// own screen, and a change can end when the screen that started it is closed.

import { useSyncExternalStore } from "react";
import type { TeamProblem } from "../skills/team";

interface Work {
  working: ReadonlySet<string>;
  problems: ReadonlyMap<string, TeamProblem>;
}

let work: Work = { working: new Set(), problems: new Map() };
const listeners = new Set<() => void>();

function set(next: Partial<Work>): void {
  work = { ...work, ...next };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** By the id of the plugin. */
export function useTeamWork(): Work {
  return useSyncExternalStore(subscribe, () => work);
}

/** Say why the last change to the plugin `id` failed. */
export function reportProblem(id: string, problem: TeamProblem): void {
  set({ problems: new Map([...work.problems, [id, problem]]) });
}

export function forgetProblem(id: string): void {
  if (work.problems.has(id)) set({ problems: new Map([...work.problems].filter(([other]) => other !== id)) });
}

/** Run `job`, which changes the plugin `id` and shows the result. Null,
 *  without running it, while another change to the same one is under way. */
export async function workOn<T>(id: string, job: () => Promise<T>): Promise<T | null> {
  if (work.working.has(id)) return null;
  set({ working: new Set([...work.working, id]) });
  try {
    return await job();
  } finally {
    set({ working: new Set([...work.working].filter((other) => other !== id)) });
  }
}
