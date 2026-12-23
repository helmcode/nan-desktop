// The plugin being created. The core opens a draft with the screen and
// forgets it, with its credentials, when the screen closes; the draft of a
// plugin that was created is already gone by then. It can start with a skill
// of a chat.

import { useCallback, useEffect, useMemo, useState } from "react";
import { checkDraft } from "../skills/skills";
import { commitDraft, discardDraft, getPlugin, openDraft, savePluginSkill } from "./api";
import type { PluginView, Seed, SkillRequest } from "./types";
import { useFresh } from "./useFresh";

/** Why the skill it starts with could not be added. */
export interface Unseeded {
  /** Null when the skill still lacks something that the user has to write. */
  error: unknown;
}

export interface PluginDraft {
  plugin: PluginView | null;
  /** The draft could not be opened or read. */
  failed: boolean;
  unseeded: Unseeded | null;
  refresh: () => Promise<void>;
  /** Create the plugin in the whole app, or in `project`. */
  commit: (name: string, description: string, project: string | null) => Promise<PluginView>;
}

function requestOf(seed: Seed): SkillRequest | null {
  if (seed.kind === "chat") return seed;
  const { title, description, instructions } = seed;
  if (checkDraft({ title, description, instructions, references: [] })) return null;
  return { kind: "form", name: null, title, description, instructions, added: [], removed: [] };
}

/** Add the skill to the draft `id`. Null if it was added. */
async function plant(id: string, seed: Seed): Promise<Unseeded | null> {
  const skill = requestOf(seed);
  if (!skill) return { error: null };
  try {
    const { base } = await getPlugin({ scope: "draft", id });
    await savePluginSkill({ owner: { scope: "draft", id }, base, skill });
    return null;
  } catch (error) {
    return { error: error ?? new Error() };
  }
}

/** `seed` must be the same object while the screen is open. */
export function usePluginDraft(seed: Seed | null): PluginDraft {
  const [id, setId] = useState<string | null>(null);
  const [unseeded, setUnseeded] = useState<Unseeded | null>(null);
  const [unopened, setUnopened] = useState(false);

  useEffect(() => {
    let open = true;
    const opening = openDraft();
    const start = async (): Promise<void> => {
      const { id: opened } = await opening;
      const left = seed && open ? await plant(opened, seed) : null;
      if (!open) return;
      setUnseeded(left);
      setId(opened);
    };
    void start().catch(() => open && setUnopened(true));
    return () => {
      open = false;
      void opening.then((draft) => discardDraft(draft.id)).catch(() => undefined);
    };
  }, [seed]);

  const read = useMemo(() => (id === null ? null : () => getPlugin({ scope: "draft", id })), [id]);
  const { value, failed, refresh } = useFresh(read);
  const commit = useCallback(
    (name: string, description: string, project: string | null) =>
      id === null ? Promise.reject(new Error("no draft")) : commitDraft({ id, name, description, project }),
    [id],
  );
  return { plugin: value, failed: failed || unopened, unseeded, refresh, commit };
}
