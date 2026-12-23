// The plugins of one project, or why its folder cannot be read.

import type { PluginRoute } from "./PluginScreen";
import { PluginRows } from "./PluginRows";
import { usePluginStrings } from "./strings";
import type { InProject } from "./types";

export function ProjectRows({
  label,
  listed,
  refresh,
  onRoute,
}: {
  label: string;
  listed: InProject;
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
      damaged={listed.unreadable.map(({ dir, reason }) => ({ owner: { scope: "project", project, dir }, dir, reason }))}
      refresh={refresh}
      onRoute={onRoute}
    />
  );
}
