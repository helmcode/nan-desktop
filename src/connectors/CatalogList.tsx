// The "Available" section of Settings → Connectors: known services with
// their server address ready, a search box over them, and each one a click
// away from the add dialog.

import { useState } from "react";
import { useT } from "../i18n";
import { matches, type CatalogEntry } from "./catalog";
import { CATALOG_LOGOS } from "./catalogLogos";

export function CatalogList({
  entries,
  connecting,
  onPick,
}: {
  entries: readonly CatalogEntry[];
  /** The key of the entry being connected, if any. */
  connecting: string | null;
  onPick: (entry: CatalogEntry) => void;
}) {
  const k = useT().connectors.catalog;
  const [query, setQuery] = useState("");
  if (entries.length === 0) return null;
  const shown = entries.filter((entry) => matches(entry, query, k.about[entry.key]));
  return (
    <>
      <div className="connector-catalog-head">
        <h2 className="settings-subtitle" id="connector-catalog-title">
          {k.title}
        </h2>
        <input
          type="search"
          className="connector-catalog-search"
          aria-label={k.search}
          placeholder={k.search}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </div>
      <p className="section-lede">{k.lede}</p>
      <ul className="connector-catalog" aria-labelledby="connector-catalog-title">
        {shown.map((entry) => (
          <li key={entry.key} className="connector-catalog-item">
            <span className="connector-logo-tile" aria-hidden="true">
              <img className="connector-logo" src={CATALOG_LOGOS[entry.key]} alt="" />
            </span>
            <div className="connector-catalog-text">
              <span className="connector-catalog-name">{entry.name}</span>
              <span className="connector-catalog-about">{k.about[entry.key]}</span>
              <span className="connector-catalog-by">
                {k.by(entry.publisher)}
                {" · "}
                <span title={entry.setup === "own_client" ? k.ownClientHint : undefined}>
                  {entry.setup === "automatic" ? k.automatic : k.ownClient}
                </span>
              </span>
            </div>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              aria-label={k.connect(entry.name)}
              disabled={connecting !== null}
              onClick={() => onPick(entry)}
            >
              {connecting === entry.key ? k.connecting : k.connectShort}
            </button>
          </li>
        ))}
      </ul>
      {shown.length === 0 && <p className="grant-empty">{k.noMatch}</p>}
    </>
  );
}
