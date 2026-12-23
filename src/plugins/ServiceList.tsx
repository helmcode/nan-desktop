// The services of the catalog with a search box. `children` gives each one
// its action.

import { useState, type ReactNode } from "react";
import { CATALOG, matches, type CatalogEntry } from "../connectors/catalog";
import { ConnectorMark } from "../connectors/ConnectorMark";
import { useT } from "../i18n";

export function ServiceList({
  labels,
  note,
  children,
}: {
  labels: { title: string; search: string; noMatch: string };
  /** A remark about a service, if any. */
  note?: (entry: CatalogEntry) => string | null;
  children: (entry: CatalogEntry) => ReactNode;
}) {
  const k = useT().connectors.catalog;
  const [query, setQuery] = useState("");
  const shown = CATALOG.filter((entry) => matches(entry, query, k.about[entry.key]));
  return (
    <>
      <input
        type="search"
        className="text-input"
        aria-label={labels.search}
        placeholder={labels.search}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      {shown.length === 0 && <p className="skill-hint">{labels.noMatch}</p>}
      <ul className="plugin-services" aria-label={labels.title}>
        {shown.map((entry) => {
          const remark = note?.(entry);
          return (
            <li key={entry.key} className="plugin-service">
              <span className="connector-logo-tile" aria-hidden="true">
                <ConnectorMark entry={entry} />
              </span>
              <div className="plugin-text">
                <strong>{entry.name}</strong>
                <span className="skill-hint">{k.about[entry.key]}</span>
                {entry.setup === "own_client" && <span className="skill-hint">{k.ownClient}</span>}
                {remark && <span className="skill-hint">{remark}</span>}
              </div>
              {children(entry)}
            </li>
          );
        })}
      </ul>
    </>
  );
}
