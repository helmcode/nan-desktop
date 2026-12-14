// The mark that stands for a connector in a list: the brand logo when its
// address is a catalog service, its initial otherwise.

import { catalogEntryFor } from "./catalog";
import { CATALOG_LOGOS } from "./catalogLogos";
import { ConnectorLetter } from "./ConnectorLetter";

export function ConnectorMark({ name, url }: { name: string; url: string }) {
  const entry = catalogEntryFor(url);
  if (!entry) return <ConnectorLetter name={name} />;
  return <img className="connector-menu-logo" src={CATALOG_LOGOS[entry.key]} alt="" />;
}
