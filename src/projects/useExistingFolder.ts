import { useEffect, useState } from "react";
import { prepareFolder, resolveFolder } from "./api";
import type { Project } from "./store";

const pending = new Map<string, ReturnType<typeof prepareFolder>>();
export function useExistingFolder(profile: string, project: Project | undefined,
  apply: (grant: string) => Promise<void>, scope: string) {
  const [missing, mark] = useState(false);
  const [attempt, reset] = useState(0);
  const id = project?.id;
  const grant = project?.folderGrantId;
  const title = project?.title;
  useEffect(() => {
    let live = true;
    mark(false);
    if (!id || !title) return;
    if (grant) {
      void resolveFolder(profile, id).then(value => {
        if (live) mark(value !== grant);
      }).catch(() => { if (live) mark(true); });
    } else {
      const key = JSON.stringify([scope, id]);
      const request = pending.get(key) ?? prepareFolder(profile, title);
      pending.set(key, request);
      void request.then(async folder => {
        if (live) await apply(folder.id);
      }).catch(() => { if (live) mark(true); }).finally(() => pending.delete(key));
    }
    return () => { live = false; };
  }, [scope, profile, id, grant, title, attempt]);
  return { missing, retry: () => reset(n => n + 1) };
}
