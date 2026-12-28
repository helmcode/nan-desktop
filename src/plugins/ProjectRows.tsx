// The plugins of one project, or why its folder cannot be read.

import type { PluginRoute } from "./PluginScreen";
import { PluginRows } from "./PluginRows";
import { usePluginStrings } from "./strings";
import type { InProject, PluginView } from "./types";

export function ProjectRows({
  label,
  listed,
  stage,
  refresh,
  onRoute,
}: {
  label: string;
  listed: InProject;
  stage?: (plugin: PluginView, enabled: boolean) => void;
  refresh: () => Promise<void>;
  onRoute: (route: PluginRoute) => void;
}) {
  const p = usePluginStrings();
  const { project } = listed;
  if (listed.error) return <p className="inline-error">{p.project.failed}</p>;
  return (
    <PluginRows
      label={label}
      plugins={listed.plugins}
      stage={stage}
      damaged={listed.unreadable.map(({ dir, reason }) => ({ owner: { scope: "project", project, dir }, dir, reason }))}
      refresh={refresh}
      onRoute={onRoute}
    />
  );
}
