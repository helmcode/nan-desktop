// The buttons of a piece of a plugin.

import { IconPencil, IconTrash } from "../icons";
import { usePluginStrings } from "./strings";

export function PieceActions({
  name,
  busy,
  onEdit,
  onRemove,
}: {
  name: string;
  busy: boolean;
  onEdit: () => void;
  /** Not given for the only piece of an installed plugin. */
  onRemove?: () => void;
}) {
  const s = usePluginStrings().piece;
  return (
    <>
      <button type="button" className="icon-btn" aria-label={s.edit(name)} title={s.edit(name)} disabled={busy} onClick={onEdit}>
        <IconPencil size={16} />
      </button>
      {onRemove && (
        <button
          type="button"
          className="icon-btn"
          aria-label={s.remove(name)}
          title={s.remove(name)}
          disabled={busy}
          onClick={onRemove}
        >
          <IconTrash size={16} />
        </button>
      )}
    </>
  );
}
