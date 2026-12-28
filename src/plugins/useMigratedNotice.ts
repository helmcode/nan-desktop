// Whether to say that the connectors and skills are plugins now: on the first
// visit to Plugins of an account that had any.

import { useEffect, useState } from "react";
import { useProjectLibrary } from "../projects/ProjectProvider";

export function useMigratedNotice(migrated: boolean): boolean {
  const account = useProjectLibrary()?.key;
  const [shown, setShown] = useState(false);
  useEffect(() => {
    if (!migrated || !account) return;
    const seen = `nan.plugins.migrated.${account}`;
    try {
      if (localStorage.getItem(seen)) return;
      localStorage.setItem(seen, "1");
      setShown(true);
    } catch {
      // Without storage it would come back on every visit.
    }
  }, [migrated, account]);
  return shown;
}
