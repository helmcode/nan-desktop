// Sharing an installed plugin with the team, in its detail. A plugin that
// cannot be shared has nothing here.

import { useId, useState } from "react";
import { useT } from "../i18n";
import { shareFailureText, type TeamProps } from "../skills/teamText";
import { errorCode } from "./errors";
import { ShareDialog, type ShareMode } from "./ShareDialog";
import { usePluginStrings } from "./strings";
import { sharedText, stillUsedText } from "./TeamParts";
import { withShared } from "./teamState";
import { useTeamAnswer } from "./useTeamAnswer";
import type { PluginView } from "./types";
import { useTeamShare, type Shareable } from "./useTeamShare";

export function TeamShare({
  team,
  plugin,
  reread,
}: {
  team: TeamProps;
  plugin: PluginView;
  /** Read the plugin again. */
  reread: () => Promise<void>;
}) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.team;
  const share = useTeamShare(team, plugin, reread);
  const answer = useTeamAnswer(team);
  const reasonId = useId();
  /** What was on screen when the dialog opened. */
  const [sharing, setSharing] = useState<({ mode: ShareMode } & Shareable) | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  if (!sharing && (!share || team.sharing === null)) return null;

  const off = !team.sharing;
  const button = (mode: ShareMode, text: string, { skill, state, bundleOf }: Shareable) => (
    <button
      type="button"
      className="btn btn-secondary"
      disabled={off}
      aria-describedby={off ? reasonId : undefined}
      onClick={() => {
        setNotice(null);
        setSharing({ mode, skill, state, bundleOf });
      }}
    >
      {text}
    </button>
  );

  const body = () => {
    if (!share) return null;
    if (share.kind === "outgrown") return <p>{s.stillShared}</p>;
    if (share.kind === "failed") {
      const reason = { code: errorCode(share.error) ?? "" };
      return (
        <p className="inline-error" role="alert">
          {shareFailureText(t, { problem: "invalid", reason, detail: null }, plugin.name).text}{" "}
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => void share.retry()}>
            {t.skills.team.retry}
          </button>
        </p>
      );
    }
    const { skill, state, edited } = share;
    const row = team.state.view.skills.find((meta) => meta.id === team.state.view.links[skill.id]?.remote_id);
    const stillUsed = row && stillUsedText(p, row);
    return (
      <>
        {row && <p>{sharedText(p, row)}</p>}
        {state.kind !== "local" && state.reason && <p className="skill-hint">{s.reason(state.reason)}</p>}
        {stillUsed && <p className="skill-hint">{stillUsed}</p>}
        {edited && <p className="skill-hint">{s.unshared}</p>}
        <div className="plugin-actions">
          {state.kind === "local" && button("share", s.share, share)}
          {state.kind !== "local" && edited && button("reshare", s.shareAgain, share)}
          {state.kind === "approved" && state.audience === "people" && !edited && button("people", s.changePeople, share)}
        </div>
        {off && (
          <p className="skill-hint" id={reasonId}>
            {t.skills.team.shareOff}
          </p>
        )}
      </>
    );
  };

  return (
    <section className="plugin-section" aria-label={s.title}>
      <h2>{s.title}</h2>
      {notice && (
        <p className="skills-notice" role="status">
          {notice}
        </p>
      )}
      {body()}
      {sharing && (
        <ShareDialog
          skill={sharing.skill}
          mode={sharing.mode}
          current={sharing.state}
          team={team}
          bundleOf={sharing.bundleOf}
          onView={(done, row) =>
            answer(team.state.view, (view) => withShared(view, done, sharing.skill.id, row))
          }
          onCancel={() => setSharing(null)}
          onShared={(title, chosen) => {
            // Without a choice, it goes to those who had it.
            const target = chosen ?? (sharing.state.kind === "local" ? null : sharing.state);
            setNotice(
              target?.audience !== "people"
                ? s.sent(title)
                : sharing.mode === "people"
                  ? s.peopleSaved
                  : s.sharedWithPeople(title, target.recipients.length),
            );
            setSharing(null);
          }}
        />
      )}
    </section>
  );
}
