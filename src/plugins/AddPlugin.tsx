// The ways to add a plugin to a project.

import { Dialog } from "./Dialog";
import type { PluginRoute } from "./PluginScreen";
import { usePluginStrings } from "./strings";

export function AddPlugin({
  project,
  onRoute,
  onClose,
}: {
  project: string;
  onRoute: (route: PluginRoute) => void;
  onClose: () => void;
}) {
  const p = usePluginStrings();
  return (
    <Dialog title={p.project.add} busy={false} onClose={onClose}>
      <div className="plugin-choices">
        <button type="button" className="btn btn-secondary" onClick={() => onRoute({ kind: "available", project })}>
          {p.available.see}
        </button>
        <button type="button" className="btn btn-secondary" onClick={() => onRoute({ kind: "create", project })}>
          {p.create}
        </button>
        <button type="button" className="btn btn-secondary" onClick={() => onRoute({ kind: "import", project })}>
          {p.import.title}
        </button>
      </div>
    </Dialog>
  );
}
