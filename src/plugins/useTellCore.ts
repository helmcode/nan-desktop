// What the core cannot know by itself: what the servers of the catalog are
// for, in the user's language, and which project is on screen.

import { useEffect } from "react";
import { CATALOG } from "../connectors/catalog";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { describeServers } from "./api";
import { tellShown, useOnScreen } from "./useOnScreen";

export function useTellCore(project: Project | null): void {
  const { about } = useT().connectors.catalog;
  useEffect(() => {
    const texts = Object.fromEntries(CATALOG.map(({ key, url }) => [url, about[key]]));
    // Without them those plugins only lack a description.
    void describeServers(texts).catch(() => undefined);
  }, [about]);

  // Nothing may be on screen, and the core may remember what was.
  useEffect(tellShown, []);
  useOnScreen(project);
}
