import { useCallback, useEffect, useMemo, useState } from "react";
import { approveProjectSkill, listProjectSkills, type ProjectSkill } from "./api";

export type { ProjectSkill } from "./api";

type Result = { scope: string; rows: ProjectSkill[]; error: boolean };

export function useProjectSkills(projectId: string | null, grantId: string | null) {
  const scope = JSON.stringify([projectId, grantId]);
  const [result, setResult] = useState<Result>();
  const [revision, setRevision] = useState(0);
  const refresh = useCallback(() => setRevision(n => n + 1), []);

  useEffect(() => {
    if (!projectId || !grantId) {
      setResult(undefined);
      return;
    }
    let current = true;
    setResult(prev => prev?.scope === scope ? prev : undefined);
    void listProjectSkills(projectId, grantId).then(rows => {
      if (current) setResult({ scope, rows, error: false });
    }).catch(() => {
      if (current) setResult({ scope, rows: [], error: true });
    });
    return () => { current = false; };
  }, [scope, projectId, grantId, revision]);

  const data = result?.scope === scope ? result : undefined;
  const approve = useCallback(async (id: string, connected: boolean) => {
    if (!projectId || !grantId || !data?.rows.some(row => row.id === id)) {
      throw new Error("Project skill unavailable");
    }
    await approveProjectSkill(projectId, grantId, id, connected);
    refresh();
  }, [data, projectId, grantId, refresh]);
  const skills = useMemo(() => data?.rows.filter(row => row.approved) ?? [], [data]);
  const pending = useMemo(() => data?.rows.filter(row => !row.approved) ?? [], [data]);
  const project = projectId && grantId ? { project_id: projectId, grant_id: grantId } : null;
  return { hasFolder: Boolean(grantId), project, skills, pending, approve, refresh, error: data?.error ?? false };
}
