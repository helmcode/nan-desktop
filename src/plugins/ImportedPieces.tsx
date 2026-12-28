// What importing a plugin adds and what it leaves out.

import { useMemo } from "react";
import { useT } from "../i18n";
import { notAdded, type Notice, type Preview } from "./importing";
import { readable, visible } from "./review";
import { ConnectorToReview, FileToRead, Pieces, Section, SkillToReview } from "./ReviewParts";
import { usePluginStrings } from "./strings";
import { pluginUsing, type PluginView } from "./types";

export function ImportedPieces({ preview, plugins }: { preview: Preview; plugins: readonly PluginView[] }) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.import;
  const shown = useMemo(() => readable(preview), [preview]);
  const connectors = Object.entries(shown.connectors);
  const others = shown.files.filter((file) => file.role === "other" || file.role === "manifest");
  const lines = notAdded(t, p, shown.left_out);
  const has = (test: (notice: Notice) => boolean, text: string): string[] => (shown.notices.some(test) ? [text] : []);
  const repeated = (url: string): string[] => {
    const plugin = pluginUsing(url, plugins);
    return plugin === null ? [] : [p.connector.repeated(visible(plugin))];
  };
  return (
    <>
      {connectors.length + shown.skills.length > 0 && (
        <Section title={s.added}>
          <Pieces>
            {connectors.map(([slug, spec]) => (
              <ConnectorToReview
                key={slug}
                spec={spec}
                notes={[
                  ...has((one) => one.kind === "sign_in" && one.connector === spec.name, s.signIn),
                  ...repeated(preview.connectors[slug].url),
                ]}
              />
            ))}
            {shown.skills.map((skill) => (
              <SkillToReview
                key={skill.name}
                review={shown}
                skill={skill}
                notes={has((one) => one.kind === "skill_needs_more" && one.skill === skill.name, s.needsMore)}
              />
            ))}
          </Pieces>
          {others.map((file) => (
            <FileToRead key={file.path} file={file} />
          ))}
        </Section>
      )}
      {lines.length > 0 && (
        <Section title={s.notAdded}>
          <Pieces>
            {lines.map(({ what, why }, index) => (
              <li key={index} className="plugin-piece">
                <div className="plugin-text">
                  <strong>{what}</strong>
                  <span className="skill-hint">{why}</span>
                </div>
              </li>
            ))}
          </Pieces>
        </Section>
      )}
    </>
  );
}
