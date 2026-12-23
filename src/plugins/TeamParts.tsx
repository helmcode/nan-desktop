// What the lists and the detail of the team's plugins share.

import type { ReactNode } from "react";
import { useI18n, useT } from "../i18n";
import { IconPlug } from "../icons";
import { formatDate, recipientLabel, teamProblemText, type TeamProps } from "../skills/SkillsView";
import { isServed, type TeamMeta, type TeamProblem } from "../skills/team";
import type { PluginRoute } from "./PluginScreen";
import { usePluginStrings, type PluginStrings } from "./strings";
import type { TeamPlugin } from "./teamAdapter";

export function TeamProblemNote({ problem, team, onRetry }: { problem: TeamProblem; team: TeamProps; onRetry?: () => void }) {
  const t = useT();
  const p = usePluginStrings();
  return (
    <div className="plugin-section">
      <p className="inline-error" role="alert">
        {teamProblemText(t, problem)}
      </p>
      {problem === "expired" ? (
        <div className="plugin-actions">
          <button type="button" className="btn btn-secondary btn-sm" onClick={team.onSignIn}>
            {t.skills.team.signIn}
          </button>
        </div>
      ) : (
        onRetry && (
          <div className="plugin-actions">
            <button type="button" className="btn btn-secondary btn-sm" onClick={onRetry}>
              {p.tryAgain}
            </button>
          </div>
        )
      )}
    </div>
  );
}

/** Who sees what the user shared, or why nobody does. */
export function sharedText({ team: s }: PluginStrings, meta: TeamMeta): string {
  if (meta.status === "approved" && meta.audience === "people") return s.people(meta.recipients?.length ?? 0);
  if (meta.status === "approved" || meta.status === "rejected" || meta.status === "hidden") return s.status[meta.status];
  return s.status.pending;
}

/** Who keeps using what the user shared while its last version is not
 *  approved. Null when that does not apply. */
export function stillUsedText({ team: s }: PluginStrings, meta: TeamMeta): string | null {
  if (!meta.mine || meta.status === "approved" || !isServed(meta)) return null;
  return meta.audience === "people" ? s.stillWithPeople(meta.recipients?.length ?? 0) : s.stillApproved;
}

/** Where it comes from, or what became of it, and when it was published. */
export function TeamFacts({ plugin: { meta, publisher, updated } }: { plugin: TeamPlugin }) {
  const { t, locale } = useI18n();
  const p = usePluginStrings();
  const s = p.team;
  const date = formatDate(updated, locale);
  const people = meta.status === "approved" && meta.audience === "people" ? (meta.recipients ?? []) : [];
  const origin = meta.shared_with_me ? s.sharedWithYou(publisher) : publisher && s.publisher(publisher);
  return (
    <>
      {meta.mine ? (
        <span title={people.map(recipientLabel).join(", ") || undefined}>{sharedText(p, meta)}</span>
      ) : (
        origin && <span>{origin}</span>
      )}
      {meta.mine && meta.reject_reason && <span>{s.reason(meta.reject_reason)}</span>}
      {date && <span>{s.updated(date)}</span>}
      {meta.featured && <span>{t.skills.team.featured}</span>}
    </>
  );
}

export function TeamRow({
  plugin,
  onRoute,
  facts,
  children,
}: {
  plugin: TeamPlugin;
  onRoute: (route: PluginRoute) => void;
  /** More facts, after those of the plugin. */
  facts?: ReactNode;
  children: ReactNode;
}) {
  return (
    <li className="plugin-row">
      <IconPlug size={20} />
      <div className="plugin-text">
        <button type="button" className="plugin-open" onClick={() => onRoute({ kind: "team", id: plugin.id })}>
          {plugin.name}
        </button>
        {plugin.description && <span className="skill-hint">{plugin.description}</span>}
        <span className="plugin-facts">
          <TeamFacts plugin={plugin} />
          {facts}
        </span>
      </div>
      <div className="plugin-actions">{children}</div>
    </li>
  );
}
