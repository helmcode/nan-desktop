// Whether the model is told about a skill on its own (the "Connected"
// switch). A team skill's switch lives in the core's team cache index as
// the list of ids the user turned off; every other cached skill is on.

import type { CacheView } from "./team";

export function isTeamConnected(view: CacheView, id: string): boolean {
  return !(view.disconnected ?? []).includes(id);
}

export function withTeamConnected(view: CacheView, id: string, connected: boolean): CacheView {
  const rest = (view.disconnected ?? []).filter((other) => other !== id);
  return { ...view, disconnected: connected ? rest : [...rest, id].sort() };
}
