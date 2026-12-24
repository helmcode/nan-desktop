// Save a plugin, or one of its skills, in a file that the user picks.

import { useState } from "react";
import { useT } from "../i18n";
import { exportPlugin } from "./api";
import { pluginErrorText } from "./errors";
import { usePluginStrings } from "./strings";
import { ownerOf, type PluginView, type SkillView } from "./types";

export function ExportButton({ plugin, skill = null }: { plugin: PluginView; skill?: SkillView | null }) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.export;
  const [saving, setSaving] = useState(false);
  const [done, setDone] = useState<{ of: string; saved: boolean; error: unknown } | null>(null);
  const { base } = plugin;
  // What happened is only said of the version that is on screen.
  const shown = JSON.stringify([ownerOf(plugin), base, skill?.name]);
  const { saved, error } = done?.of === shown ? done : { saved: false, error: null };

  const run = async (): Promise<void> => {
    if (base === null) return;
    setSaving(true);
    setDone(null);
    try {
      const saved = await exportPlugin({ owner: ownerOf(plugin), base, skill: skill?.name ?? null });
      setDone({ of: shown, saved, error: null });
    } catch (error) {
      setDone({ of: shown, saved: false, error });
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <button
        type="button"
        className={skill ? "btn btn-ghost btn-sm" : "btn btn-secondary"}
        aria-label={skill ? s.skillOne(skill.title) : undefined}
        aria-busy={saving}
        disabled={saving || base === null}
        onClick={() => void run()}
      >
        {skill ? s.skill : s.plugin}
      </button>
      {saved && (
        <span className="skill-hint" role="status">
          {s.saved}
        </span>
      )}
      {error !== null && (
        <span className="inline-error" role="alert">
          {pluginErrorText(t, p, error, plugin.scope)}
        </span>
      )}
    </>
  );
}
