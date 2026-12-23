// The Plugins link of the sidebar. A dot says that the open project has
// something to review.

import { IconPlug } from "../icons";
import "./plugins.css";
import { usePluginStrings } from "./strings";

export function PluginsLink({
  active,
  collapsed,
  toReview,
  onOpen,
}: {
  active: boolean;
  /** Only the icon shows. */
  collapsed: boolean;
  toReview: boolean;
  onOpen: () => void;
}) {
  const p = usePluginStrings();
  return (
    <button
      type="button"
      className={`sidebar-link${active ? " active" : ""}`}
      aria-current={active ? "page" : undefined}
      aria-label={toReview ? p.linkToReview : undefined}
      title={toReview ? p.linkToReview : collapsed ? p.title : undefined}
      onClick={onOpen}
    >
      <span className="plugin-link-icon">
        <IconPlug size={16} />
        {toReview && <span className="plugin-link-dot" />}
      </span>
      <span className="sidebar-label">{p.title}</span>
    </button>
  );
}
