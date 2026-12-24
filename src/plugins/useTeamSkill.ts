// The content of a plugin of the team, read when its screen opens.

import { useEffect, useState } from "react";
import { loadLatest, problemForError, type TeamMeta, type TeamProblem, type TeamSkill } from "../skills/team";

export type TeamContent = { skill: TeamSkill } | { problem: TeamProblem };

/** `content` is null while it is being read. */
export function useTeamSkill(
  profileId: string,
  meta: TeamMeta | undefined,
): { content: TeamContent | null; retry: () => void } {
  const [read, setRead] = useState<{ version: string; content: TeamContent } | null>(null);
  const version = meta && JSON.stringify([meta.id, meta.status, meta.updated_at]);
  useEffect(() => {
    if (!meta || version === undefined || read?.version === version) return;
    let current = true;
    const show = (content: TeamContent): void => {
      if (current) setRead({ version, content });
    };
    void loadLatest(profileId, meta).then(show, (error: unknown) => show({ problem: problemForError(error) }));
    return () => {
      current = false;
    };
  }, [profileId, meta, version, read]);
  return { content: read && read.version === version ? read.content : null, retry: () => setRead(null) };
}
