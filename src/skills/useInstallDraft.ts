import { useLayoutEffect, useRef, useState } from "react";
import { useProjectLibrary } from "../projects/ProjectProvider";
import { discardInstall, prepareInstall, type InstallDraft, type InstallSource } from "./api";

function discard(draft: InstallDraft) {
  // The core also expires abandoned drafts if the window closes during IPC.
  void discardInstall(draft.draft_id).catch(() => undefined);
}

/** Own exactly one preview, including while the native file chooser is open.
 * A late picker result cannot reopen a closed view or cross account scopes. */
export function useInstallDraft(sourceKey?: unknown) {
  const scope = useProjectLibrary()?.key;
  const [draft, setDraft] = useState<(InstallDraft & { source: InstallSource["source"] }) | null>(null);
  const current = useRef<InstallDraft | null>(null);
  const revision = useRef(0);

  function cancel() {
    revision.current++;
    if (current.current) discard(current.current);
    current.current = null;
    setDraft(null);
  }

  useLayoutEffect(() => {
    setDraft(null);
    return () => {
      revision.current++;
      if (current.current) discard(current.current);
      current.current = null;
    };
  }, [scope, sourceKey]);

  async function prepare(source: InstallSource) {
    const attempt = ++revision.current;
    const result = await prepareInstall(source);
    if (!result) return;
    if (attempt !== revision.current) {
      discard(result);
      return;
    }
    if (current.current) discard(current.current);
    const preview = { ...result, source: source.source };
    current.current = preview;
    setDraft(preview);
  }

  function finish() {
    if (!draft || current.current !== draft) return false;
    current.current = null;
    setDraft(null);
    return true;
  }

  return { draft, prepare, cancel, finish };
}

/** Selection is a second action after installation. An earlier confirmation
 * must not replace a different active skill or select a now-inaccessible one. */
export function useSelectionStillCurrent(project: string | null, grant: string | null, title: string | null) {
  const latest = useRef({ project, grant, title });
  useLayoutEffect(() => {
    latest.current = { project, grant, title };
  }, [project, grant, title]);
  return (destination: string | null) => latest.current.title === title && (
    destination === null || (latest.current.project === destination && !!grant && latest.current.grant === grant)
  );
}
