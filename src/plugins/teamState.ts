// Putting the answer of the core for one plugin of the team into the library
// as it is now. The rest of an answer may be older, as the ones for others can
// come in another order.

import { withRow, type CacheView, type TeamMeta } from "../skills/team";

type Records<T> = Record<string, T> | undefined;

function withEntry<T>(into: Records<T>, from: Records<T>, id: string): Record<string, T> {
  const next = { ...into };
  delete next[id];
  return from && id in from ? { ...next, [id]: from[id] } : next;
}

function withItem(into: string[] | undefined, from: string[] | undefined, id: string): string[] {
  const rest = (into ?? []).filter((other) => other !== id);
  return from?.includes(id) ? [...rest, id] : rest;
}

/** `view` with the use of `id` as it is in `done`. */
export function withUseOf(view: CacheView, done: CacheView, id: string): CacheView {
  return {
    ...view,
    adopted: withItem(view.adopted, done.adopted, id),
    disconnected: withItem(view.disconnected, done.disconnected, id),
    project_ids: withEntry(view.project_ids, done.project_ids, id),
    cached: withEntry(view.cached, done.cached, id),
  };
}

/** `view` with the link of the user's skill `skill` as it is in `done`. */
export function withLinkOf(view: CacheView, done: CacheView, skill: string): CacheView {
  return { ...view, links: withEntry(view.links, done.links, skill) };
}

/** `view` once `skill` was shared as `row`. */
export function withShared(view: CacheView, done: CacheView, skill: string, row: TeamMeta): CacheView {
  return withRow(withLinkOf(view, done, skill), row);
}

/** Whether the library was read again after `before`: only that, and sharing
 *  a skill, put other rows in it. */
export function isReread(view: CacheView, before: CacheView): boolean {
  return view.skills !== before.skills;
}
