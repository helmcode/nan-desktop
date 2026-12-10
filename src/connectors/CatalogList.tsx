// The "Available" section of Settings → Connectors: known services with
// their server address ready, each one a click away from the add dialog.

import { useT } from "../i18n";
import type { CatalogEntry } from "./catalog";
import { CATALOG_LOGOS } from "./catalogLogos";

export function CatalogList({
  entries,
  onPick,
}: {
  entries: readonly CatalogEntry[];
  onPick: (entry: CatalogEntry) => void;
}) {
  const k = useT().connectors.catalog;
  if (entries.length === 0) return null;
  return (
    <>
      <h2 className="settings-subtitle" id="connector-catalog-title">
        {k.title}
      </h2>
      <p className="section-lede">{k.lede}</p>
      <ul className="connector-catalog" aria-labelledby="connector-catalog-title">
        {entries.map((entry) => (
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
              onClick={() => onPick(entry)}
            >
              {k.connectShort}
            </button>
          </li>
        ))}
      </ul>
    </>
  );
}
