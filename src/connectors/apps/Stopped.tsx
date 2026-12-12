// Why a view stopped, with a Reload button.

import { useT } from "../../i18n";

export function Stopped({ hidden, text, onReload }: { hidden: boolean; text: string; onReload: () => void }) {
  const s = useT().connectors.apps;
  return (
    <div className="mcp-app-state" hidden={hidden}>
      <p className="preview-note" role="alert">
        {text}
      </p>
      <button type="button" className="btn btn-secondary btn-sm" onClick={onReload}>
        {s.reload}
      </button>
    </div>
  );
}
