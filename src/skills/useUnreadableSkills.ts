// The skills the core cannot read, for the Skills view's "could not be
// read" list.

import { useCallback, useEffect, useState } from "react";
import { listUnreadableSkills } from "./api";
import type { UnreadableSkill } from "./skills";

/** The unreadable skills, fetched again whenever `key` changes and on
 *  `refresh()`. A failed fetch shows none. */
export function useUnreadableSkills(key: unknown): { unreadable: UnreadableSkill[]; refresh: () => void } {
  const [unreadable, setUnreadable] = useState<UnreadableSkill[]>([]);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    let live = true;
    listUnreadableSkills()
      .then((found) => (Array.isArray(found) ? found : []))
      .catch((): UnreadableSkill[] => [])
      .then((found) => {
        if (live) setUnreadable((current) => (current.length === 0 && found.length === 0 ? current : found));
      });
    return () => {
      live = false;
    };
  }, [key, tick]);
  const refresh = useCallback(() => setTick((n) => n + 1), []);
  return { unreadable, refresh };
}
