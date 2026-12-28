// The name and description of the plugin being created, taken from its only
// piece until the user writes them.

import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { detailsFrom, NO_DETAILS, pieceCount, type Details, type PluginView } from "./types";

export function useDetails(plugin: PluginView): {
  details: Details;
  /** Whether a piece filled some field. */
  filled: boolean;
  set: (field: keyof Details, value: string) => void;
} {
  const { about } = useT().connectors.catalog;
  const [details, setDetails] = useState(NO_DETAILS);
  const latest = useRef({ plugin, about });
  latest.current = { plugin, about };
  const pieces = JSON.stringify([
    plugin.connectors.map(({ id, name, url }) => [id, name, url]),
    plugin.skills.map(({ name, title, description }) => [name, title, description]),
  ]);

  useEffect(() => {
    setDetails((prev) => detailsFrom(prev, latest.current.plugin, latest.current.about));
  }, [pieces]);

  const taken = [details.name, details.description].some((field) => !field.typed && field.value !== "");
  return {
    details,
    filled: taken && pieceCount(plugin) === 1,
    set: (field, value) => setDetails((prev) => ({ ...prev, [field]: { value, typed: true } })),
  };
}
