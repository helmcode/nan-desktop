// What is sent to the team, who will see it, and the confirmation.

import { useRef, useState } from "react";
import { useDialogFocus } from "../components/useDialogFocus";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconFile, IconX } from "../icons";
import { Markdown } from "../Markdown";
import type { Skill } from "../skills/skills";
import {
  MAX_RECIPIENTS,
  MAX_SHARED_TITLE_CHARS,
  filterPeople,
  shareSkill,
  type CacheView,
  type LocalBundle,
  type Person,
  type ShareAudience,
  type ShareFailure,
  type ShareState,
  type ShareTarget,
  type TeamMeta,
} from "../skills/team";
import { recipientLabel, shareFailureText, type TeamProps } from "../skills/teamText";
import { focusSoon, useSharePeople } from "./useSharePeople";

/** What the share dialog does: a first share, a new version, or only who
 *  can see it (people sharing: same bundle, new recipients). */
export type ShareMode = "share" | "reshare" | "people";

/** A member as listed in the picker: name, else email. */
function personLabel(person: Person): string {
  return person.name.trim() || person.email || person.user_id;
}

/** The email shown under a member's name, only when it says something more
 *  (enterprise-api sends the email as the name: never show it twice). */
function personDetail(person: Person): string {
  const name = person.name.trim();
  return name && person.email && name.toLowerCase() !== person.email.toLowerCase() ? person.email : "";
}

function ShareProblemLine({
  failure,
  title,
  onSignIn,
  gone,
}: {
  failure: ShareFailure;
  title: string;
  onSignIn: () => void;
  /** Who left the org, by name (recipient_not_member). */
  gone: string[];
}) {
  const t = useT();
  const { text, detail } = shareFailureText(t, failure, title);
  const { problem } = failure;
  return (
    <p
      className={problem === "rate_limited" || problem === "offline" ? "skills-notice" : "inline-error"}
      role="alert"
      data-testid="share-problem"
    >
      {text}
      {problem === "expired" && (
        <>
          {" "}
          <button type="button" className="btn btn-ghost btn-sm" onClick={onSignIn}>
            {t.skills.team.signIn}
          </button>
        </>
      )}
      {gone.length > 0 && (
        <>
          <br />
          {t.skills.team.peopleGone(gone.join(", "))}
        </>
      )}
      {detail && (
        <>
          <br />
          <small className="share-problem-detail">{t.skills.team.problemDetail(detail)}</small>
        </>
      )}
    </p>
  );
}

/**
 * The confirmation before sharing: EXACTLY what teammates will see (title,
 * description, the rendered instructions, the file names) and the warning.
 * Who sees it: the whole team (an admin approves it first) or specific
 * people (served to them at once). The people option only appears when the
 * server lists the members (`GET /api/skills/people`); an older server
 * answers 404 and the dialog stays the org share it always was.
 */
export function ShareDialog({
  skill,
  mode,
  current,
  team,
  bundleOf,
  onView,
  onCancel,
  onShared,
}: {
  skill: Skill;
  mode: ShareMode;
  /** The skill's share state when the dialog opened (its audience and recipients). */
  current: ShareState;
  team: TeamProps;
  /** What is sent, with another name if that one is taken. */
  bundleOf: (name?: string) => Promise<LocalBundle>;
  /** What the team has now, and the row of this skill. */
  onView: (done: CacheView, row: TeamMeta) => void;
  onCancel: () => void;
  onShared: (title: string, target: ShareTarget | null) => void;
}) {
  const t = useT();
  const s = t.skills.team;
  const initialAudience: ShareAudience = current.kind !== "local" ? current.audience : "org";
  const initialRecipients = current.kind !== "local" ? current.recipients : [];
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<ShareFailure | null>(null);
  const [audience, setAudience] = useState<ShareAudience>(mode === "people" ? "people" : initialAudience);
  const [picked, setPicked] = useState<string[]>(() => initialRecipients.map((r) => r.user_id));
  const [query, setQuery] = useState("");
  const { source, known, found, searchServer, retry } = useSharePeople(team.profileId, query.trim());
  // The editor allows longer titles than the library: it is said as the
  // dialog opens, and a share that the server will refuse is not offered.
  const titleTooLong = [...skill.title].length > MAX_SHARED_TITLE_CHARS;
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const chipsRef = useRef<HTMLUListElement | null>(null);
  const dialog = useDialogFocus<HTMLDivElement>(cancelRef, busy);
  const cancel = (): void => {
    if (!busy) onCancel();
  };
  useEscape(true, (e) => {
    e.preventDefault();
    cancel();
  });

  // The choice is offered unless the server has no per-person sharing (a
  // 404 on /people), and always when the skill already goes to people (its
  // recipients must stay editable). While the members load, "Specific
  // people" is shown but disabled; a failed load keeps it, with the reason
  // and a retry, instead of silently leaving only the org share.
  const alreadyPeople = initialAudience === "people" || mode === "people";
  const choosing = source.kind !== "unsupported" || alreadyPeople;
  const peopleLoading = source.kind === "loading" && !alreadyPeople;
  const toPeople = choosing && audience === "people";
  // While the members load the server's support is unknown: an org share
  // sends no audience (what an older server always understood).
  const target: ShareTarget | null = !choosing || (peopleLoading && audience === "org")
    ? null
    : toPeople
      ? { audience: "people", recipients: picked, names: Object.fromEntries(picked.map((id) => [id, pickedLabel(id)])) }
      : { audience: "org" };
  const noneChosen = toPeople && picked.length === 0;

  const toggle = (userId: string): void => {
    setPicked((prev) => {
      if (prev.includes(userId)) return prev.filter((id) => id !== userId);
      return prev.length >= MAX_RECIPIENTS ? prev : [...prev, userId];
    });
  };

  const confirm = async (): Promise<void> => {
    if (busy || titleTooLong || noneChosen) return;
    setBusy(true);
    setFailure(null);
    const link = team.state.view.links[skill.id] ?? null;
    const result = await shareSkill(team.profileId, skill, link, team.state.view.skills, target, bundleOf);
    setBusy(false);
    if (result.ok) {
      onView(result.view, result.meta);
      onShared(skill.title, target);
      return;
    }
    setFailure({ problem: result.problem, reason: result.reason, detail: result.detail, recipients: result.recipients });
  };

  /** Remove a chosen person; focus moves to the next chip, else the search. */
  const removePicked = (userId: string): void => {
    const index = picked.indexOf(userId);
    const next = picked[index + 1] ?? picked[index - 1] ?? null;
    toggle(userId);
    focusSoon(() => {
      const chip = next ? chipsRef.current?.querySelector<HTMLButtonElement>(`[data-person="${next}"]`) : null;
      return chip ?? searchRef.current;
    });
  };
  // People the server said are no longer in the org (400 recipient_not_member).
  const goneIds = new Set(
    (failure?.problem === "recipient_not_member" ? (failure.recipients ?? []) : []).map((id) => id.toLowerCase()),
  );
  const gone = new Set(picked.filter((id) => goneIds.has(id.toLowerCase())));

  const people = source.kind === "ready" ? source.people : [];
  // Who is picked, by name: the member list first, the row's own names for
  // anyone the list no longer has (they left the org meanwhile).
  function pickedLabel(userId: string): string {
    const person = known[userId];
    if (person) return personLabel(person);
    const recipient = initialRecipients.find((r) => r.user_id === userId);
    return recipient ? recipientLabel(recipient) : userId;
  }
  // The server's answer for this exact search when the org is larger than
  // one page (the page in hand filtered meanwhile), else a local filter.
  const matches =
    searchServer && query.trim()
      ? found?.query === query.trim()
        ? found.people
        : filterPeople(people, query)
      : filterPeople(people, query);
  const title =
    mode === "people"
      ? s.dialogPeopleTitle
      : mode === "reshare"
        ? s.dialogResubmitTitle
        : toPeople
          ? s.dialogPeopleShareTitle
          : s.dialogTitle;
  const action = busy ? s.sharing : mode === "people" ? s.save : mode === "reshare" ? s.reshare : s.confirm;

  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={cancel}>
      <div
        ref={dialog}
        className="modal share-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="share-title"
        aria-describedby="share-warning"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <h2 id="share-title">{title}</h2>
        <p className="modal-note">{s.dialogLede}</p>
        <div className="share-preview" aria-label={s.dialogLede}>
          <p className="skill-title">{skill.title}</p>
          <p className="skill-description">{skill.description}</p>
          <div className="share-preview-body">
            <Markdown text={skill.instructions} />
          </div>
          {skill.references.length > 0 && (
            <>
              <p className="skill-label">{s.referencesLabel}</p>
              <ul className="skill-files">
                {skill.references.map((reference) => (
                  <li key={reference.name} className="skill-file">
                    <IconFile size={14} />
                    <span className="skill-file-name">{reference.name}</span>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
        {choosing && (
          <fieldset className="artifact-scopes">
            <legend className="artifact-label">{s.audienceLegend}</legend>
            {(["org", "people"] as const).map((option) => (
              <label key={option} className="artifact-radio">
                <input
                  type="radio"
                  name="skill-audience"
                  value={option}
                  checked={audience === option}
                  disabled={option === "people" && peopleLoading}
                  onChange={() => setAudience(option)}
                />
                <span>{option === "org" ? s.audienceOrg : s.audiencePeople}</span>
              </label>
            ))}
            {peopleLoading && <span className="skill-hint">{s.peopleLoading}</span>}
          </fieldset>
        )}
        {toPeople && (
          <fieldset className="artifact-field share-people">
            <legend className="artifact-label">{s.peopleLabel}</legend>
            {picked.length > 0 && (
              <ul className="artifact-chips" aria-label={s.peopleChosen} ref={chipsRef}>
                {picked.map((userId) => (
                  <li key={userId} className="artifact-chip">
                    <span>{pickedLabel(userId)}</span>
                    {gone.has(userId) && <span className="skill-badge artifact-external">{s.personGone}</span>}
                    <button
                      type="button"
                      className="artifact-chip-remove"
                      data-person={userId}
                      aria-label={s.removePerson(pickedLabel(userId))}
                      onClick={() => removePicked(userId)}
                    >
                      <IconX size={12} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {source.kind === "loading" ? (
              <p className="skills-notice">{s.peopleLoading}</p>
            ) : source.kind !== "ready" ? (
              <p className="inline-error" role="alert">
                {s.peopleUnavailable}{" "}
                <button type="button" className="btn btn-ghost btn-sm" onClick={retry}>
                  {s.retry}
                </button>
              </p>
            ) : (
              <>
                <input
                  ref={searchRef}
                  className="text-input"
                  type="search"
                  placeholder={s.peopleSearch}
                  aria-label={s.peopleSearch}
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                />
                <ul className="artifact-members" aria-label={s.peopleLabel}>
                  {matches.length === 0 && (
                    <li className="skills-notice">{people.length === 0 ? s.peopleOnlyYou : s.peopleNone}</li>
                  )}
                  {matches.map((person) => {
                    const checked = picked.includes(person.user_id);
                    return (
                      <li key={person.user_id}>
                        <label className="artifact-radio">
                          <input
                            type="checkbox"
                            checked={checked}
                            disabled={!checked && picked.length >= MAX_RECIPIENTS}
                            onChange={() => toggle(person.user_id)}
                          />
                          <span>
                            {personLabel(person)}
                            {personDetail(person) && <span className="skill-hint"> {personDetail(person)}</span>}
                          </span>
                        </label>
                      </li>
                    );
                  })}
                </ul>
              </>
            )}
            <span className="skill-hint" aria-live="polite">
              {picked.length >= MAX_RECIPIENTS ? s.peopleMax(MAX_RECIPIENTS) : s.peopleSelected(picked.length)}
            </span>
          </fieldset>
        )}
        <p id="share-warning" className="share-warning">
          {toPeople ? s.warningPeople : s.warning}
        </p>
        {titleTooLong ? (
          <p className="inline-error" role="alert" data-testid="share-problem">
            {s.titleTooLong(MAX_SHARED_TITLE_CHARS)}
          </p>
        ) : (
          failure && (
            <ShareProblemLine
              failure={failure}
              title={skill.title}
              onSignIn={team.onSignIn}
              gone={[...gone].map(pickedLabel)}
            />
          )
        )}
        <div className="modal-actions">
          <button ref={cancelRef} type="button" className="btn btn-ghost" disabled={busy} onClick={cancel}>
            {t.skills.cancel}
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || titleTooLong || noneChosen}
            onClick={() => void confirm()}
          >
            {action}
          </button>
        </div>
      </div>
    </div>
  );
}
