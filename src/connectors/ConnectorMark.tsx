// Catalog rows and saved connectors show the brand logo when available
// and the first letter of the displayed name otherwise.

import { catalogEntryFor, type CatalogEntry } from "./catalog";
import { CATALOG_LOGOS } from "./catalogLogos";
import { ConnectorLetter } from "./ConnectorLetter";

type ConnectorMarkProps = { entry: CatalogEntry } | { name: string; url: string };

export function ConnectorMark(props: ConnectorMarkProps) {
  const inCatalog = "entry" in props;
  const entry = inCatalog ? props.entry : catalogEntryFor(props.url);
  const logo = entry && CATALOG_LOGOS[entry.key];
  if (!logo) return <ConnectorLetter name={inCatalog ? props.entry.name : props.name} />;
  return <img className={inCatalog ? "connector-logo" : "connector-menu-logo"} src={logo} alt="" />;
}
