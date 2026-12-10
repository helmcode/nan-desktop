// The chat models the composer's slider offers: loaded once at boot, served
// order first, then ranked by the catalog's intelligence.

import { useEffect, useState, type Dispatch, type SetStateAction } from "react";
import { rankModels } from "../intelligence/intelligence";
import { listModels, loadModelCatalog } from "./api";

/**
 * The offered model ids, fastest first. When the selected model is not
 * served, `setModel` moves to the headliner, or to `fallback` when nothing
 * is served. Offline or without a key the list stays empty and the
 * selection is kept: sending surfaces the error.
 */
export function useChatModels(setModel: Dispatch<SetStateAction<string>>, fallback: string): string[] {
  const [models, setModels] = useState<string[]>([]);
  useEffect(() => {
    let live = true;
    void listModels()
      .then(async (served) => {
        if (!live) return;
        setModels(served);
        setModel((current) => (served.includes(current) ? current : (served[0] ?? fallback)));
        const catalog = await loadModelCatalog().catch(() => []);
        if (live) setModels(rankModels(served, catalog));
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [setModel, fallback]);
  return models;
}
