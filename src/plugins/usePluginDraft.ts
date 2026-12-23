// The plugin being created. The core opens a draft with the screen and
// forgets it, with its credentials, when the screen closes; the draft of a
// plugin that was created is already gone by then.

import { useCallback, useEffect, useMemo, useState } from "react";
import { commitDraft, discardDraft, getPlugin, openDraft } from "./api";
import type { PluginView } from "./types";
import { useFresh } from "./useFresh";

export interface PluginDraft {
  plugin: PluginView | null;
  /** The draft could not be opened or read. */
  failed: boolean;
  refresh: () => Promise<void>;
  /** Create the plugin in the whole app, or in `project`. */
  commit: (name: string, description: string, project: string | null) => Promise<PluginView>;
}

export function usePluginDraft(): PluginDraft {
  const [id, setId] = useState<string | null>(null);
  const [unopened, setUnopened] = useState(false);

  useEffect(() => {
    let open = true;
    const opening = openDraft();
    opening.then(
      (draft) => open && setId(draft.id),
      () => open && setUnopened(true),
    );
    return () => {
      open = false;
      void opening.then((draft) => discardDraft(draft.id)).catch(() => undefined);
    };
  }, []);

  const read = useMemo(() => (id === null ? null : () => getPlugin({ scope: "draft", id })), [id]);
  const { value, failed, refresh } = useFresh(read);
  const commit = useCallback(
    (name: string, description: string, project: string | null) =>
      id === null ? Promise.reject(new Error("no draft")) : commitDraft({ id, name, description, project }),
    [id],
  );
  return { plugin: value, failed: failed || unopened, refresh, commit };
}
