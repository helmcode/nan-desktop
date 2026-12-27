// The name and the description of a plugin.

import { usePluginStrings } from "./strings";
import { MAX_PLUGIN_DESCRIPTION, MAX_PLUGIN_NAME } from "./types";

export function DetailsFields({
  autoFocus = false,
  name,
  description,
  onChange,
}: {
  autoFocus?: boolean;
  name: string;
  description: string;
  onChange: (field: "name" | "description", value: string) => void;
}) {
  const s = usePluginStrings().form;
  return (
    <>
      <label className="artifact-field">
        <span className="artifact-label">{s.name}</span>
        <input
          type="text"
          className="text-input"
          autoFocus={autoFocus}
          value={name}
          maxLength={MAX_PLUGIN_NAME}
          onChange={(e) => onChange("name", e.target.value)}
        />
      </label>
      <label className="artifact-field">
        <span className="artifact-label">{s.description}</span>
        <input
          type="text"
          className="text-input"
          value={description}
          maxLength={MAX_PLUGIN_DESCRIPTION}
          onChange={(e) => onChange("description", e.target.value)}
        />
      </label>
    </>
  );
}
