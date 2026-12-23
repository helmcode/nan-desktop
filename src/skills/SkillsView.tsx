// The Skills view (T14/S1 + S4): the user's own local skills ("Mine": use,
// edit, delete, and "Share with my team" when the org allows it) and, on
// Helmcode, the team library ("Team": view, use, duplicate). A three-field
// form (name, what it is for, instructions) plus optional reference files;
// the user never sees the generated SKILL.md or its frontmatter.

import { useEffect, useRef, useState, type Dispatch, type ReactNode, type SetStateAction } from "react";
import "./skills.css";
import { ScopePicker, ScopeLabel, useScopeStrings, type SkillScope } from "./ScopePicker";
import { useDialogFocus } from "../components/useDialogFocus";
import { useEscape } from "../escapeLayers";
import { useI18n, useT, type Strings } from "../i18n";
import { Markdown } from "../Markdown";
import { IconArrowLeft, IconBolt, IconFile, IconPencil, IconPlus, IconTrash, IconX } from "../icons";
import { stopUsingTeamSkill, type ImportSource, type InstallSource } from "./api";
import { useProjectLibrary } from "../projects/ProjectProvider";
import { ExportSkillButton } from "./ExportSkillButton";
import { InstallPreview } from "./InstallPreview";
import { useInstallDraft } from "./useInstallDraft";
import { useInstallStrings } from "./installStrings";
import { isTeamConnected, withTeamConnected } from "./connected";
import { ConnectedSwitch } from "./ConnectedSwitch";
import { SkillFiles } from "./SkillFiles";
import { UnreadableSkills } from "./UnreadableSkills";
import { useArmedDelete } from "./useArmedDelete";
import { useUnreadableSkills } from "./useUnreadableSkills";
import {
  REFERENCE_ACCEPT,
  addReferenceFiles,
  checkDraft,
  cleanTitle,
  createSkill,
  deleteSkill,
  draftFromSkill,
  emptyDraft,
  folderErrorText,
  resolvedTitle,
  skillErrorText,
  updateSkill,
  type Skill,
  type SkillDraft,
} from "./skills";
import {
  startUsingTeamSkill,
  fetchPeople,
  filterPeople,
  peopleComplete,
  isAdopted,
  isBundleCached,
  scopedTeamView,
  loadTeamSkill,
  problemForError,
  MAX_RECIPIENTS,
  MAX_SHARED_TITLE_CHARS,
  ownTeamSkillForEdit,
  type Person,
  type Recipient,
  type ShareAudience,
  type ShareFailure,
  shareSkill,
  shareStateFor,
  type ShareTarget,
  teamLibrary,
  type ShareState,
  type TeamMeta,
  type TeamProblem,
  type TeamSkill,
  type CacheView,
  type LocalBundle,
  type TeamState,
} from "./team";

/** The team side of the view (Helmcode only; `null` hides all of it). */
export type TeamProps = {
  activeProjectId?: string | null;
  profileId: string;
  /** The org's `skills_sharing` flag: share is enabled only with it, shown
   *  disabled (with the reason) when it is off, and absent while unknown. */
  sharing: boolean | null;
  state: TeamState;
  onState: Dispatch<SetStateAction<TeamState>>;
  onRetry: () => void;
  /** Turn a team skill on in the chat (it is put in use and its bundle
   *  cached first). */
  onUse: (meta: TeamMeta) => void;
  /** The session-expired flow. */
  onSignIn: () => void;
};

export type SkillsViewProps = {
  projectReview?: ReactNode;
  skills: Skill[];
  activeProjectId?: string | null;
  onProjectInstalled?: (skill: Skill, projectId: string) => void;
  /** The skills could not be listed. */
  loadError: boolean;
  /** The open form (null shows the list). Owned by the shell so "Save as
   *  skill" in a chat can open it preloaded. */
  form: SkillFormDraft | null;
  onFormChange: (form: SkillFormDraft | null) => void;
  onSaved: (skill: Skill) => void;
  /** A skill changed outside the form (files added or removed). */
  onUpdated: (skill: Skill) => void;
  onDeleted: (id: string) => void;
  onUse: (skill: Skill) => void;
  onBack: () => void;
  /** S4: the team library and sharing. `null` (NaN) hides both. */
  team?: TeamProps | null;
};

type Tab = "mine" | "team";

/** What the share dialog does: a first share, a new version, or only who
 *  can see it (people sharing: same bundle, new recipients). */
export type ShareMode = "share" | "reshare" | "people";

/** Pause after the last keystroke before searching the server's members. */
const PEOPLE_SEARCH_DELAY_MS = 250;

/** True when the draft holds anything closing it would throw away. */
/**
 * Round 15 (D3/D4): a draft for the form plus why it opened from a chat,
 * so the review hint can say it. `fallback`: "Save as skill" asked the model
 * but no summary arrived (the chat's start was copied instead). `proposed`:
 * the model called save_chat_as_skill without the user asking for it.
 */
export type SkillFormDraft = SkillDraft & {
  origin?: "fallback" | "proposed";
  /** The linked copy received a suffix to preserve an existing local skill. */
  linkedCopyTitle?: string;
};

/** The review hint above a form opened from a chat. */
export function reviewHintFor(
  s: { reviewHint: string; reviewHintDistilled: string; reviewHintFallback: string; reviewHintProposed: string },
  form: SkillFormDraft,
): string {
  if (form.origin === "proposed") return s.reviewHintProposed;
  if (form.origin === "fallback") return s.reviewHintFallback;
  return form.distilled ? s.reviewHintDistilled : s.reviewHint;
}

function draftHasContent(form: SkillDraft): boolean {
  return (
    form.title.trim() !== "" ||
    form.description.trim() !== "" ||
    form.instructions.trim() !== "" ||
    form.references.length > 0
  );
}

export function SkillsView({
  projectReview,
  skills,
  activeProjectId,
  onProjectInstalled,
  loadError,
  form,
  onFormChange,
  onSaved,
  onUpdated,
  onDeleted,
  onUse,
  onBack,
  team = null,
}: SkillsViewProps) {
  const t = useT();
  const s = t.skills;
  const install = useInstallDraft(form);
  const strings = useInstallStrings();
  const library = useProjectLibrary();
  const [tab, setTab] = useState<Tab>("mine");
  const projectKey = useProjectLibrary()?.key;
  const armedDelete = useArmedDelete();
  const [listError, setListError] = useState("");
  const [notice, setNotice] = useState("");
  const [importing, setImporting] = useState<ImportSource | "default" | null>(null);
  const [sharing, setSharing] = useState<{ skill: Skill; mode: ShareMode; state: ShareState } | null>(null);
  const showTabs = !form && team !== null;
  const activeTab: Tab = showTabs ? tab : "mine";
  const formOpen = form !== null;
  const formFilled = form !== null && draftHasContent(form);
  const { unreadable, refresh: refreshUnreadable } = useUnreadableSkills(skills);

  // Round 14 (C2): Esc closes the form before it reaches the Settings surface,
  // which would otherwise exit Settings. Captured, so it runs before the
  // surface's own handler (B1/B2). Round 14 review (F1): a draft that holds
  // anything is never closed or wiped this way -- only its own Cancel/Back
  // button closes it -- and an Escape that cancels an IME composition is not a
  // dismissal at all. Round 14 review (F2): only the innermost open surface
  // consumes the key (see escapeLayers).
  useEscape(formOpen && !install.draft, (e) => {
    // Consumed either way, so the Settings surface behind the form stays put.
    e.preventDefault();
    if (!formFilled) onFormChange(null);
  });

  const remove = async (skill: Skill): Promise<void> => {
    if (!armedDelete.confirm(skill.id)) return;
    try {
      await deleteSkill(skill.id);
      setListError("");
      onDeleted(skill.id);
    } catch {
      setListError(s.errors.delete);
    }
  };

  const pickTab = (next: Tab): void => {
    setTab(next);
    setNotice("");
  };

  const runImport = async (source: ImportSource | { source: "default"; name: string }): Promise<void> => {
    if (importing) return;
    const request = typeof source === "string" ? { source } : source;
    setImporting(request.source);
    setListError("");
    setNotice("");
    try {
      await install.prepare(request);
    } catch (err) {
      setListError(folderErrorText(t, err));
    } finally {
      setImporting(null);
    }
  };

  if (install.draft) {
    const update = install.draft.source === "default"
      ? skills.find(skill => skill.name === install.draft?.name)
      : undefined;
    return <section className="settings skills-view" aria-labelledby="skills-title">
      <header className="settings-header">
        <h1 id="skills-title">{strings.review}</h1>
      </header>
      <div className="settings-body">
        <InstallPreview key={install.draft.draft_id} draft={install.draft}
          activeProjectId={update ? null : activeProjectId} initialConnected={update?.connected}
          onCancel={install.cancel} onInstalled={(saved, projectId) => {
            if (!install.finish()) return;
            if (projectId !== null) {
              onProjectInstalled?.(saved, projectId);
              onFormChange(null);
              const title = library?.projects?.find(project => project.id === projectId)?.title;
              setNotice(strings.installed(saved.title, title ?? s.title));
            } else {
              onSaved(saved);
              if (!form) setNotice(s.imported(saved.title));
            }
          }} />
      </div>
    </section>;
  }

  return (
    <section className="settings skills-view" aria-labelledby="skills-title">
      <header className="settings-header">
        <button type="button" className="btn btn-ghost btn-sm" onClick={form ? () => onFormChange(null) : onBack}>
          <IconArrowLeft size={16} />
          {form ? s.title : s.back}
        </button>
        <h1 id="skills-title">{form ? (form.id ? s.formEditTitle : s.formNewTitle) : s.title}</h1>
        {!form && <p className="section-lede">{activeTab === "team" ? s.team.intro : s.intro}</p>}
        {form && <p className="skill-hint">{team?.sharing ? s.team.draftHint : s.privateCopy}</p>}
        {showTabs && (
          <div className="skills-tabs" role="tablist" aria-label={s.team.tabsLabel}>
            {(["mine", "team"] as const).map((key) => (
              <button
                key={key}
                type="button"
                role="tab"
                id={`skills-tab-${key}`}
                aria-selected={activeTab === key}
                aria-controls={`skills-panel-${key}`}
                className={`skills-tab${activeTab === key ? " active" : ""}`}
                onClick={() => pickTab(key)}
              >
                {key === "mine" ? s.team.tabMine : s.team.tabTeam}
              </button>
            ))}
          </div>
        )}
      </header>
      <div
        className="settings-body"
        {...(showTabs ? { role: "tabpanel", id: `skills-panel-${activeTab}`, "aria-labelledby": `skills-tab-${activeTab}` } : {})}
      >
        {notice && (
          <p className="skills-notice" role="status">
            {notice}
          </p>
        )}
        {form ? (
          <SkillForm onPrepare={install.prepare} form={form} skills={skills} onChange={onFormChange} onSaved={onSaved} onUpdated={onUpdated} />
        ) : activeTab === "team" && team ? (
          <TeamPanel key={projectKey}
            team={team}
            skills={skills}
            onUseTeam={team.onUse}
            onDuplicated={(created) => {
              onSaved(created);
              setTab("mine");
              setNotice(s.team.duplicated(created.title));
            }}
            onEditOwn={(skill, created, originalTitle) => {
              // A new linked copy joins the list first; then its form opens
              // (both land in the same render, so the form wins).
              if (created) onSaved(skill);
              setTab("mine");
              setNotice("");
              const draft: SkillFormDraft = draftFromSkill(skill);
              if (created && skill.title !== cleanTitle(originalTitle)) draft.linkedCopyTitle = skill.title;
              onFormChange(draft);
            }}
          />
        ) : (
          <>
            {loadError && (
              <p className="inline-error" role="alert">
                {s.errors.load}
              </p>
            )}
            {listError && (
              <p className="inline-error" role="alert">
                {listError}
              </p>
            )}
            {projectReview}
            <UnreadableSkills skills={unreadable} onDeleted={refreshUnreadable} />
            {skills.length === 0 ? (
              <div className="skills-empty">
                <IconBolt size={28} />
                <p className="empty-title">{s.emptyTitle}</p>
                <p className="empty-hint">{s.emptyHint}</p>
                <button type="button" className="btn btn-primary" onClick={() => onFormChange(emptyDraft())}>
                  <IconPlus size={16} />
                  {s.create}
                </button>
                <ImportButtons importing={importing} onImport={runImport} />
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => onFormChange({ ...emptyDraft(), ...s.weeklyExample })}>
                  {s.tryExample}
                </button>
              </div>
            ) : (
              <>
                <div className="skills-toolbar">
                  <ImportButtons importing={importing} onImport={runImport} />
                  <button type="button" className="btn btn-primary btn-sm" onClick={() => onFormChange(emptyDraft())}>
                    <IconPlus size={16} />
                    {s.newSkill}
                  </button>
                </div>
                {team !== null && team.sharing === false && (
                  <p className="skill-hint" id="skills-share-off">
                    {s.team.shareOff}
                  </p>
                )}
                {team?.sharing && team.state.problem && (
                  <p className="skill-hint" role="status">{s.team.visibilityUnknown}</p>
                )}
                <ul className="grant-list skills-list" aria-label={s.title}>
                  {skills.map((skill) => {
                    const armed = armedDelete.isArmed(skill.id);
                    // A record that could not move into a folder is read-only:
                    // no Edit, no Share, no Connected switch.
                    const readOnly = Boolean(skill.migration_failed);
                    const state: ShareState | null =
                      team?.sharing && !readOnly ? shareStateFor(skill, team.state.view) : null;
                    const canShare = state !== null && state.kind === "local";
                    const canReshare = state !== null && state.kind !== "local" && state.edited;
                    // People sharing needs no review: who can see it changes
                    // at any time (an edited copy does it with Share again).
                    const canChangePeople =
                      state !== null && state.kind === "approved" && state.audience === "people" && !state.edited;
                    // Round 15 (F3): on Helmcode the action is always visible;
                    // with the org flag off it is disabled and says why.
                    const shareOff = team !== null && team.sharing === false && !readOnly;
                    return (
                      <li key={skill.id} className="grant-card skill-card">
                        <div className="skill-text">
                          <p className="skill-title">
                            {skill.title}
                            {state && <ShareBadge state={state} />}
                          </p>
                          <p className="skill-description">{skill.description}</p>
                          {state && state.kind !== "local" && state.kind !== "pending" && state.reason && (
                            <p className="skill-share-note">{s.team.rejectReason(state.reason)}</p>
                          )}
                          {!team && <p className="skill-share-note">{s.privateCopy}</p>}
                          {state && !team?.state.problem && <ShareVersion state={state} />}
                          {canReshare && <p className="skill-share-note">{s.team.editedNote}</p>}
                          {readOnly && <p className="skill-share-note">{s.migrationFailed}</p>}
                          {skill.default_update && (
                            <p className="skill-share-note">
                              {strings.updateHint}{" "}
                              <button type="button" className="btn btn-ghost btn-sm" disabled={importing !== null}
                                aria-label={strings.reviewLabel(skill.title)}
                                onClick={() => void runImport({ source: "default", name: skill.name })}>
                                {strings.reviewUpdate}
                              </button>
                            </p>
                          )}
                          {!readOnly && (
                            <ConnectedSwitch
                              id={skill.id}
                              title={skill.title}
                              connected={skill.connected !== false}
                              onChanged={(connected) => onUpdated({ ...skill, connected })}
                            />
                          )}
                        </div>
                        <div className="grant-actions">
                          <button
                            type="button"
                            className="btn btn-primary btn-sm"
                            aria-label={s.useLabel(skill.title)}
                            onClick={() => onUse(skill)}
                          >
                            {s.use}
                          </button>
                          {!readOnly && <ExportSkillButton skill={skill} project={null} />}
                          {(canShare || canReshare) && (
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              aria-label={
                                canShare
                                  ? s.team.shareLabel(skill.title)
                                  : state !== null && "audience" in state && state.audience === "people"
                                    ? s.team.reshareLabelPeople(skill.title)
                                    : s.team.reshareLabel(skill.title)
                              }
                              onClick={() => setSharing({ skill, mode: canReshare ? "reshare" : "share", state })}
                            >
                              {canShare ? s.team.share : s.team.reshare}
                            </button>
                          )}
                          {canChangePeople && state && (
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              aria-label={s.team.changePeopleLabel(skill.title)}
                              onClick={() => setSharing({ skill, mode: "people", state })}
                            >
                              {s.team.changePeople}
                            </button>
                          )}
                          {shareOff && (
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              disabled
                              aria-label={s.team.shareLabel(skill.title)}
                              aria-describedby="skills-share-off"
                              title={s.team.shareOff}
                            >
                              {s.team.share}
                            </button>
                          )}
                          {readOnly ? (
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              aria-label={s.duplicateLabel(skill.title)}
                              onClick={() => onFormChange({ ...draftFromSkill(skill), id: null })}
                            >
                              {s.duplicateAsNew}
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              aria-label={s.editLabel(skill.title)}
                              onClick={() => onFormChange(draftFromSkill(skill))}
                            >
                              <IconPencil size={14} />
                              {s.edit}
                            </button>
                          )}
                          <button
                            type="button"
                            className={`btn btn-sm ${armed ? "btn-danger" : "btn-ghost"}`}
                            aria-label={armed ? s.deleteArmedLabel(skill.title) : s.deleteLabel(skill.title)}
                            onClick={() => void remove(skill)}
                            onBlur={() => armed && armedDelete.disarm()}
                          >
                            {armed ? s.deleteArmed : <IconTrash size={14} />}
                          </button>
                        </div>
                      </li>
                    );
                  })}
                </ul>
              </>
            )}
          </>
        )}
      </div>
      {sharing && team && (
        <ShareDialog
          skill={sharing.skill}
          mode={sharing.mode}
          current={sharing.state}
          team={team}
          onCancel={() => setSharing(null)}
          onShared={(title, target) => {
            const mode = sharing.mode;
            setSharing(null);
            if (target?.audience === "people") {
              setNotice(
                mode === "people"
                  ? s.team.peopleSaved(title)
                  : s.team.sharedWithPeople(title, target.recipients.length),
              );
            } else {
              setNotice(s.team.shared(title));
            }
          }}
        />
      )}
    </section>
  );
}

// ------------------------------------------------------------- sharing --

/** A recipient as listed: the name, or the id when the server sent none. */
export function recipientLabel(recipient: Recipient): string {
  return recipient.name.trim() || recipient.user_id;
}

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

function TeamSharingDeclined() {
  const s = useT().skills.team;
  return <span className="skill-badge skill-badge-rejected">{s.teamSharingDeclined}</span>;
}

// The badge describes the latest submission. Its audience can still
// have access to an older approved version while that change is pending.
function ShareVersion({ state }: { state: ShareState }) {
  const { skills } = useT();
  const s = skills.team;
  let note: string;
  if (state.kind === "local") note = skills.privateCopy;
  else if (!state.live) note = state.kind === "pending" ? s.notLive : s.unavailable;
  else if (state.audience === "people") {
    if (!state.recipients.length) note = s.peopleLive;
    else if (state.kind === "pending" && state.pendingAudience === "org") note = s.pendingOrgFromPeople(state.recipients.length);
    else note = s.sharedWithNames(state.recipients.map(recipientLabel).join(", "));
  } else note = state.kind === "approved" && !state.edited ? s.live : s.previousLive;
  return <p className="skill-share-note">{note}</p>;
}

function ShareBadge({ state }: { state: ShareState }) {
  const s = useT().skills.team;
  const label =
    state.kind === "local"
      ? s.statusLocal
      : state.kind === "pending"
        ? s.statusPending
        : state.kind === "approved"
          ? (state.edited ? s.statusEdited : s.statusApproved)
          : state.kind === "rejected"
            ? s.statusRejected
            : s.statusHidden;
  // Only the request to reach the whole team was declined. Existing
  // recipients keep their access to the previously approved version.
  if ((state.kind === "rejected" || (state.kind === "approved" && state.reason)) && state.audience === "people") {
    return <TeamSharingDeclined />;
  }
  if (state.kind === "approved" && state.audience === "people") {
    return <span className="skill-badge skill-badge-approved">{s.statusSharedWith(state.recipients.length)}</span>;
  }
  if (state.kind === "pending") {
    const hint = state.live ? s.pendingVersionHint : s.pendingHint;
    return (
      <span className="skill-badge skill-badge-pending" title={hint} data-testid="share-pending">
        {label}
        <span className="visually-hidden">. {hint}</span>
      </span>
    );
  }
  return <span className={`skill-badge skill-badge-${state.kind}`}>{label}</span>;
}

/** Localized text for a team problem. */
export function teamProblemText(t: Strings, problem: TeamProblem): string {
  const s = t.skills.team;
  switch (problem) {
    case "disabled":
      return s.disabled;
    case "expired":
      return s.expired;
    case "forbidden":
      return s.forbidden;
    case "rate_limited":
      return s.rateLimited;
    case "offline":
      return s.offline;
    case "invalid":
      return s.invalid;
    case "stale":
      return s.stale;
    case "name_taken":
      return s.nameTaken;
    case "library_full":
      return s.libraryFull;
    case "limit_reached":
      return s.limitReached;
    case "name_mismatch":
      return s.nameMismatch;
    case "recipient_not_member":
      return s.recipientNotMember;
    case "too_many_recipients":
      return s.peopleMax(MAX_RECIPIENTS);
    case "recipients_required":
      return s.recipientsRequired;
    case "recipient_is_author":
      return s.recipientIsAuthor;
    case "audience_invalid":
      return s.audienceInvalid;
    default:
      return s.generic;
  }
}

/**
 * Round 16 (P3): what a failed share says. A validator refusal (the core's
 * or the server's, same codes) reads through `skillErrorText`, exactly like
 * a local save error; the share-only cases (title cap, offline, generic)
 * have their own copy, and anything the app cannot name keeps the raw
 * detail next to it so the next attempt shows the true reason. A secret is
 * the exception: the save text ("not saved") is false when sharing, so it
 * has share copy naming the file, or the skill (`title`) without a path.
 */
export function shareFailureText(
  t: Strings,
  failure: ShareFailure,
  title = "SKILL.md",
): { text: string; detail: string | null } {
  const s = t.skills.team;
  const { problem, reason, detail } = failure;
  if (problem === "invalid" && reason) {
    if (reason.code === "invalid_title" || reason.code === "title_too_long") {
      return { text: s.titleTooLong(MAX_SHARED_TITLE_CHARS), detail: null };
    }
    if (reason.code === "title_empty") return { text: s.titleEmpty, detail: null };
    if (reason.code === "secret_detected") {
      return { text: s.shareSecretDetected(reason.path ?? title), detail: null };
    }
    const text = skillErrorText(t, reason);
    if (text !== t.skills.errors.generic) return { text, detail: null };
    return { text: s.invalid, detail };
  }
  switch (problem) {
    case "invalid":
      return { text: s.invalid, detail };
    case "offline":
      return { text: s.shareOffline, detail: null };
    case "generic":
      return { text: s.shareFailed, detail };
    default:
      return { text: teamProblemText(t, problem), detail: null };
  }
}

function ProblemLine({ problem, onSignIn }: { problem: TeamProblem; onSignIn: () => void }) {
  const t = useT();
  return (
    <p className={problem === "rate_limited" || problem === "offline" ? "skills-notice" : "inline-error"} role="alert">
      {teamProblemText(t, problem)}
      {problem === "expired" && (
        <>
          {" "}
          <button type="button" className="btn btn-ghost btn-sm" onClick={onSignIn}>
            {t.skills.team.signIn}
          </button>
        </>
      )}
    </p>
  );
}

function ShareProblemLine({
  failure,
  title,
  onSignIn,
  gone = [],
}: {
  failure: ShareFailure;
  title: string;
  onSignIn: () => void;
  /** Who left the org, by name (recipient_not_member). */
  gone?: string[];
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

/** The people picker's source: loading, the members, an older server
 *  without per-person sharing, or a failure. */
type PeopleSource =
  | { kind: "loading" }
  | { kind: "ready"; people: Person[]; complete: boolean }
  | { kind: "unsupported" }
  | { kind: "failed" };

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
  plugin,
  onCancel,
  onShared,
}: {
  skill: Skill;
  mode: ShareMode;
  /** The skill's share state when the dialog opened (its audience and recipients). */
  current: ShareState;
  team: TeamProps;
  /** The skill is that of a plugin: what is sent, and what to do with the
   *  answer. The dialog then keeps the focus, and stays while it is sent. */
  plugin?: {
    bundleOf: (name?: string) => Promise<LocalBundle>;
    onView: (done: CacheView, row: TeamMeta) => void;
  };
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
  const [source, setSource] = useState<PeopleSource>({ kind: "loading" });
  // A large org: the first page is not everyone, so typing searches the
  // server (`q`, an email substring) instead of only the page in hand.
  const [found, setFound] = useState<{ query: string; people: Person[] } | null>(null);
  // Every member seen so far, so a chip keeps its name after a new search.
  const [known, setKnown] = useState<Record<string, Person>>({});
  const remember = (list: Person[]): void =>
    setKnown((prev) => {
      const next = { ...prev };
      for (const person of list) next[person.user_id] = person;
      return next;
    });
  // Round 16 (UX): the editor allows longer titles than the library; say so
  // as the dialog opens and never offer a share the server will refuse.
  const titleTooLong = [...skill.title].length > MAX_SHARED_TITLE_CHARS;
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const chipsRef = useRef<HTMLUListElement | null>(null);
  // Bumped by "Try again" after the member list failed to load.
  const [attempt, setAttempt] = useState(0);
  const dialog = useDialogFocus<HTMLDivElement>(cancelRef, busy);
  useEffect(() => {
    cancelRef.current?.focus();
  }, []);
  useEffect(() => {
    let alive = true;
    setSource({ kind: "loading" });
    void fetchPeople(team.profileId).then((result) => {
      if (!alive) return;
      if ("people" in result) {
        setSource({ kind: "ready", people: result.people, complete: peopleComplete(result) });
        remember(result.people);
      } else if ("unsupported" in result) setSource({ kind: "unsupported" });
      else setSource({ kind: "failed" });
    });
    return () => {
      alive = false;
    };
  }, [team.profileId, attempt]);
  const searchServer = source.kind === "ready" && !source.complete;
  const trimmed = query.trim();
  useEffect(() => {
    if (!searchServer || !trimmed) return;
    let alive = true;
    const timer = window.setTimeout(() => {
      void fetchPeople(team.profileId, trimmed).then((result) => {
        if (!alive || !("people" in result)) return;
        setFound({ query: trimmed, people: result.people });
        remember(result.people);
      });
    }, PEOPLE_SEARCH_DELAY_MS);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [searchServer, trimmed, team.profileId]);
  // Round 14 (B1): the dialog is the innermost surface and consumes Esc
  // (round 14 review F2: only the innermost one).
  const sending = plugin !== undefined && busy;
  const cancel = (): void => {
    if (!sending) onCancel();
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
    const result = await shareSkill(team.profileId, skill, link, team.state.view.skills, target, plugin?.bundleOf);
    setBusy(false);
    if (result.ok) {
      if (plugin) plugin.onView(result.view, result.meta);
      else team.onState({ ...team.state, view: result.view });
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
    window.setTimeout(() => {
      const chip = next ? chipsRef.current?.querySelector<HTMLButtonElement>(`[data-person="${next}"]`) : null;
      (chip ?? searchRef.current)?.focus();
    }, 0);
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
    searchServer && trimmed
      ? found?.query === trimmed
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
        ref={plugin && dialog}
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
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => setAttempt((n) => n + 1)}>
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
          <button ref={cancelRef} type="button" className="btn btn-ghost" disabled={sending} onClick={cancel}>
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

// ---------------------------------------------------------- the library --

export function formatDate(value: string, locale: string): string {
  if (!value) return "";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleDateString(locale);
}

/** Where a team row comes from, as its provenance line says it. */
function provenanceFor(s: Strings["skills"]["team"], meta: TeamMeta, fallbackAuthor = ""): string {
  const author = meta.author_name || fallbackAuthor;
  if (meta.mine) {
    const names = (meta.recipients ?? []).map(recipientLabel).join(", ");
    return meta.audience === "people" && names ? s.sharedByYouWith(names) : s.sharedByYou;
  }
  return meta.shared_with_me ? s.sharedWithYou(author) : s.sharedBy(author);
}

function TeamPanel({
  team,
  skills,
  onUseTeam,
  onDuplicated,
  onEditOwn,
}: {
  team: TeamProps;
  /** The local skills (an own team skill may already have its linked copy). */
  skills: Skill[];
  onUseTeam: (meta: TeamMeta) => void;
  onDuplicated: (created: Skill) => void;
  /** Bug fix: open the author's own team skill in the form (`created`: a
   *  new linked local copy was made for it). */
  onEditOwn: (skill: Skill, created: boolean, originalTitle: string) => void;
}) {
  const { t, locale } = useI18n();
  const s = t.skills.team;
  const [viewing, setViewing] = useState<{ meta: TeamMeta; skill: TeamSkill } | null>(null);
  const [problem, setProblem] = useState<TeamProblem | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [duplicateError, setDuplicateError] = useState("");
  const libraryProjects = useProjectLibrary()?.projects;
  const projects = libraryProjects ?? [];
  const labels = useScopeStrings();
  const active = team.activeProjectId ?? null;
  const [editingScope, setEditingScope] = useState<{ id: string; activate: boolean } | null>(null);
  const restoreScopeFocus = useRef<typeof editingScope>(null);
  const [unavailableId, setUnavailableId] = useState<string | null>(null);
  const library = teamLibrary(team.state.view);
  const syncProblem = team.state.problem;

  // Round 14 (C2): Esc closes the open team skill before the Settings surface
  // sees the key (the same rule as the form and the share dialog). Round 14
  // review (F1/F2): never for an IME composition, and only when the detail is
  // the innermost open surface.
  useEscape(viewing !== null, (e) => {
    e.preventDefault();
    setViewing(null);
  });

  /** The cached bundle (fetched and cached when missing). */
  const load = async (meta: TeamMeta): Promise<TeamSkill | null> => {
    setBusyId(meta.id);
    setProblem(null);
    setDuplicateError("");
    try {
      const result = await loadTeamSkill(team.profileId, meta.id);
      if ("problem" in result) {
        setProblem(result.problem);
        return null;
      }
      const { view } = team.state;
      if (isAdopted(view, meta.id) && !(meta.id in view.cached)) {
        team.onState({ ...team.state, view: { ...view, cached: { ...view.cached, [meta.id]: meta.updated_at } } });
      }
      return result.skill;
    } catch (err) {
      setProblem(problemForError(err));
      return null;
    } finally {
      setBusyId(null);
    }
  };

  const open = async (meta: TeamMeta): Promise<void> => {
    const skill = await load(meta);
    if (skill) setViewing({ meta, skill });
  };

  const closeScope = () => {
    restoreScopeFocus.current = editingScope;
    setEditingScope(null);
  };

  const focusAction = (id: string, activate: boolean) => (node: HTMLButtonElement | null) => {
    const target = restoreScopeFocus.current;
    if (node && target?.id === id && target.activate === activate) {
      restoreScopeFocus.current = null;
      node.focus();
    }
  };

  const startUsing = async (meta: TeamMeta, ids: SkillScope, activate: boolean): Promise<void> => {
    setBusyId(meta.id);
    setDownloadingId(meta.id);
    setProblem(null);
    setDuplicateError("");
    try {
      const result = await startUsingTeamSkill(team.profileId, meta.id, ids);
      if ("problem" in result) {
        setProblem(result.problem);
        return;
      }
      closeScope();
      team.onState({ ...team.state, view: result.view });
      if (activate && (ids === null || (active && ids.includes(active)))) onUseTeam(meta);
      else if (activate) setUnavailableId(meta.id);
    } catch (err) {
      setProblem(problemForError(err));
    } finally {
      setBusyId(null);
      setDownloadingId(null);
    }
  };

  const use = async (meta: TeamMeta): Promise<void> => {
    setUnavailableId(null);
    if (isAdopted(scopedTeamView(team.state.view, active), meta.id)) {
      setDownloadingId(meta.id);
      try {
        if (await load(meta)) onUseTeam(meta);
      } catch (err) {
        setProblem(problemForError(err));
      } finally {
        setDownloadingId(null);
      }
    } else if (!libraryProjects || projects.length || isAdopted(team.state.view, meta.id)) {
      setEditingScope({ id: meta.id, activate: true });
    } else {
      await startUsing(meta, null, true);
    }
  };

  const stopUsing = async (meta: TeamMeta): Promise<void> => {
    setBusyId(meta.id);
    setProblem(null);
    setDuplicateError("");
    try {
      const view = await stopUsingTeamSkill(team.profileId, meta.id);
      closeScope();
      team.onState({ ...team.state, view });
    } catch (err) {
      setProblem(problemForError(err));
    } finally {
      setBusyId(null);
    }
  };

  const editOwn = async (meta: TeamMeta): Promise<void> => {
    setBusyId(meta.id);
    setProblem(null);
    setDuplicateError("");
    const result = await ownTeamSkillForEdit(team.profileId, meta, skills, team.state.view);
    setBusyId(null);
    if (!result.ok) {
      if ("problem" in result) setProblem(result.problem);
      else setDuplicateError(skillErrorText(t, result.error));
      return;
    }
    if (result.view !== team.state.view) team.onState({ ...team.state, view: result.view });
    onEditOwn(result.skill, result.created, meta.title);
  };

  const duplicate = async (meta: TeamMeta): Promise<void> => {
    const skill = await load(meta);
    if (!skill) return;
    try {
      const created = await createSkill({
        title: skill.title,
        description: skill.description,
        instructions: skill.instructions,
        references: skill.references.map((reference) => ({ ...reference })),
      });
      onDuplicated(created);
    } catch (err) {
      setDuplicateError(skillErrorText(t, err));
    }
  };

  if (syncProblem === "disabled") {
    return (
      <div className="skills-empty">
        <IconBolt size={28} />
        <p className="empty-title">{s.disabled}</p>
      </div>
    );
  }

  const scope = (meta: TeamMeta) => {
    const saved = team.state.view.project_ids?.[meta.id] ?? null;
    const adopted = isAdopted(team.state.view, meta.id);
    if (editingScope?.id !== meta.id) return adopted ? <>
      <ScopeLabel ids={saved} projects={projects} />
      {unavailableId === meta.id && saved && (!active || !saved.includes(active)) &&
        <p role="status" className="skill-hint">{labels.elsewhere}</p>}
    </> : null;
    const initial = adopted ? saved : active && projects.some(p => p.id === active) ? [active] : null;
    return <ScopePicker key={meta.id} projects={projects} initial={initial} multiple
      allowStop={adopted && saved !== null} busy={busyId === meta.id}
      onCancel={closeScope} onSave={ids => {
        setUnavailableId(null);
        if (ids?.length === 0) void stopUsing(meta);
        else if (adopted && saved && ids && saved.length === ids.length && saved.every(id => ids.includes(id))) {
          closeScope();
          if (editingScope.activate) setUnavailableId(meta.id);
        } else void startUsing(meta, ids, editingScope.activate);
      }}>
      {!libraryProjects && <p className="skill-hint">{labels.projectsUnavailable}</p>}
    </ScopePicker>;
  };

  const actions = (meta: TeamMeta) => (
    <>
      <button
        type="button"
        className="btn btn-primary btn-sm"
        aria-label={s.useLabel(meta.title)}
        aria-busy={downloadingId === meta.id}
        disabled={busyId === meta.id}
        ref={focusAction(meta.id, true)}
        onClick={() => void use(meta)}
      >
        {downloadingId === meta.id ? s.downloading : s.use}
      </button>
      {isAdopted(team.state.view, meta.id) && <>
        <button type="button" className="btn btn-ghost btn-sm" aria-label={labels.editLabel(meta.title)}
          ref={focusAction(meta.id, false)} disabled={busyId === meta.id}
          onClick={() => setEditingScope({ id: meta.id, activate: false })}>
          {labels.edit}
        </button>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-label={s.stopUsingLabel(meta.title)}
          disabled={busyId === meta.id}
          onClick={() => void stopUsing(meta)}
        >
          {s.stopUsing}
        </button>
      </>}
      {/* The author edits their own skill (its files too) and shares the
          new version to the same row; anyone else duplicates it. */}
      {meta.mine ? (
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-label={s.editOwnLabel(meta.title)}
          disabled={busyId === meta.id}
          onClick={() => void editOwn(meta)}
        >
          <IconPencil size={14} />
          {s.editOwn}
        </button>
      ) : (
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-label={s.duplicateLabel(meta.title)}
          disabled={busyId === meta.id}
          onClick={() => void duplicate(meta)}
        >
          {s.duplicate}
        </button>
      )}
    </>
  );

  const problems = (
    <>
      {syncProblem && <ProblemLine problem={syncProblem} onSignIn={team.onSignIn} />}
      {problem && problem !== syncProblem && <ProblemLine problem={problem} onSignIn={team.onSignIn} />}
      {duplicateError && (
        <p className="inline-error" role="alert">
          {duplicateError}
        </p>
      )}
    </>
  );

  if (viewing) {
    const { meta, skill } = viewing;
    return (
      <article className="team-skill-detail" aria-labelledby="team-skill-title">
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => setViewing(null)}>
          <IconArrowLeft size={16} />
          {s.back}
        </button>
        <h2 id="team-skill-title">{skill.title}</h2>
        <p className="skill-provenance">{provenanceFor(s, meta, skill.author_name)}</p>
        <p className="skill-description">{skill.description}</p>
        <div className="team-skill-body">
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
        {problems}
        {scope(meta)}
        {editingScope?.id !== meta.id && <div className="grant-actions">{actions(meta)}</div>}
      </article>
    );
  }

  return (
    <>
      {problems}
      {syncProblem && syncProblem !== "rate_limited" && syncProblem !== "offline" && library.length === 0 && (
        <button type="button" className="btn btn-ghost btn-sm" onClick={team.onRetry}>
          {s.retry}
        </button>
      )}
      {library.length === 0 ? (
        !syncProblem && (
          <div className="skills-empty">
            <IconBolt size={28} />
            <p className="empty-title">{s.empty}</p>
          </div>
        )
      ) : (
        <ul className="grant-list skills-list" aria-label={s.tabTeam}>
          {library.map((meta) => {
            const date = formatDate(meta.updated_at, locale);
            // In use but its current version is not cached yet: the round
            // that fetches the bundle has not finished.
            const inUse = isAdopted(team.state.view, meta.id);
            const preparing = inUse && !isBundleCached(team.state.view, meta);
            return (
              <li key={meta.id} className="grant-card skill-card">
                <div className="skill-text">
                  <p className="skill-title">
                    {meta.title}
                    {meta.mine && meta.audience === "people" && (meta.status === "rejected" || meta.reject_reason) && (
                      <TeamSharingDeclined />
                    )}
                    {meta.featured && (
                      <>
                        {" "}
                        <span className="skill-badge skill-badge-featured">{s.featured}</span>
                      </>
                    )}
                    {preparing && (
                      <>
                        {" "}
                        {/* Round 14 (C11): the badge explains what it waits for. */}
                        <span className="skill-badge skill-badge-preparing" title={s.preparingHint}>
                          {s.preparing}
                        </span>
                      </>
                    )}
                  </p>
                  <p className="skill-description">{meta.description}</p>
                  <p className="skill-provenance">
                    {provenanceFor(s, meta)}
                    {date && ` · ${s.updated(date)}`}
                  </p>
                  {scope(meta)}
                  {inUse && !preparing && editingScope?.id !== meta.id && (
                    <ConnectedSwitch
                      id={`team:${meta.id}`}
                      title={meta.title}
                      connected={isTeamConnected(team.state.view, meta.id)}
                      onChanged={(on) =>
                        team.onState({ ...team.state, view: withTeamConnected(team.state.view, meta.id, on) })
                      }
                    />
                  )}
                </div>
                {editingScope?.id !== meta.id && <div className="grant-actions">
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    aria-label={s.viewLabel(meta.title)}
                    disabled={busyId === meta.id}
                    onClick={() => void open(meta)}
                  >
                    {s.view}
                  </button>
                  {actions(meta)}
                </div>}
              </li>
            );
          })}
        </ul>
      )}
    </>
  );
}

// ------------------------------------------------------------- the form --

/** "Import folder" and "Import zip": the core opens the native dialog. */
/** "Import folder" and "Import zip". While an import runs both say they
 *  are busy and ignore clicks, and the one pressed reads "Importing…". */
function ImportButtons({
  importing,
  onImport,
}: {
  importing: ImportSource | "default" | null;
  onImport: (source: ImportSource) => Promise<void>;
}) {
  const s = useT().skills;
  const strings = useInstallStrings();
  const sources: Array<{ source: ImportSource; label: string }> = [
    { source: "folder", label: s.importFolder },
    { source: "zip", label: strings.archive },
  ];
  return (
    <>
      {sources.map(({ source, label }) => (
        <button
          key={source}
          type="button"
          className="btn btn-ghost btn-sm"
          aria-label={label}
          aria-busy={importing !== null}
          onClick={() => void onImport(source)}
        >
          {importing === source ? s.importing : label}
        </button>
      ))}
    </>
  );
}

function SkillForm({
  form,
  onPrepare,
  skills,
  onChange,
  onSaved,
  onUpdated,
}: {
  form: SkillFormDraft;
  onPrepare: (source: InstallSource) => Promise<void>;
  skills: Skill[];
  onChange: (form: SkillFormDraft | null) => void;
  onSaved: (skill: Skill) => void;
  onUpdated: (skill: Skill) => void;
}) {
  const t = useT();
  const s = t.skills;
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const labels = useInstallStrings();
  const fileInput = useRef<HTMLInputElement | null>(null);

  const set = (patch: Partial<SkillFormDraft>): void => onChange({ ...form, ...patch });
  // The destination is chosen during review. A global collision is only a hint.
  const resolved = form.id ? "" : resolvedTitle(form.title, skills);
  const current = form.id ? skills.find((skill) => skill.id === form.id) : undefined;
  const renamed = resolved !== "" && resolved !== cleanTitle(form.title);

  const attach = async (list: FileList | null): Promise<void> => {
    if (!list || list.length === 0) return;
    const { references, problem } = await addReferenceFiles(form.references, Array.from(list));
    set({ references });
    setError(problem ? skillErrorText(t, problem) : "");
    if (fileInput.current) fileInput.current.value = "";
  };

  const save = async (): Promise<void> => {
    if (saving) return;
    const input = {
      title: form.title,
      description: form.description,
      instructions: form.instructions,
      references: form.references,
    };
    const problem = checkDraft(input);
    if (problem) {
      setError(skillErrorText(t, problem));
      return;
    }
    setSaving(true);
    setError("");
    try {
      if (form.id) onSaved(await updateSkill(form.id, input));
      else await onPrepare({ source: "form", input });
    } catch (err) {
      setError(skillErrorText(t, err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      className="skill-form"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {form.linkedCopyTitle && (
        <p className="skills-notice" role="status">{s.team.linkedCopy(form.linkedCopyTitle)}</p>
      )}
      {form.fromChat && (
        <p className="skill-review-hint" role="note">
          {reviewHintFor(s, form)}
        </p>
      )}
      <label className="skill-field">
        <span className="skill-label">{s.nameLabel}</span>
        <input
          type="text"
          className="text-input"
          value={form.title}
          placeholder={s.namePlaceholder}
          maxLength={120}
          aria-describedby={renamed ? "skill-name-resolved" : undefined}
          onChange={(e) => set({ title: e.currentTarget.value })}
        />
      </label>
      {/* D8: a plain description wired to the input, not a live region:
          role=status would announce it on every keystroke. */}
      {renamed && (
        <span className="skill-hint" id="skill-name-resolved">
          {labels.duplicate}
        </span>
      )}
      <label className="skill-field">
        <span className="skill-label">{s.purposeLabel}</span>
        <input
          type="text"
          className="text-input"
          value={form.description}
          placeholder={s.purposePlaceholder}
          aria-describedby="skill-purpose-hint"
          maxLength={1024}
          onChange={(e) => set({ description: e.currentTarget.value })}
        />
      </label>
      {/* Round 14 (C12): the guide stays visible, wrapped like the
          instructions hint, so it is described to assistive tech too. */}
      <span className="skill-hint" id="skill-purpose-hint">
        {s.purposeHint}
      </span>
      <label className="skill-field">
        <span className="skill-label">{s.instructionsLabel}</span>
        <textarea
          className="text-input skill-instructions"
          value={form.instructions}
          placeholder={s.instructionsPlaceholder}
          rows={12}
          onChange={(e) => set({ instructions: e.currentTarget.value })}
        />
      </label>
      <span className="skill-hint">{s.instructionsHint}</span>

      <div className="skill-field">
        <span className="skill-label">{s.filesLabel}</span>
        <span className="skill-hint">{s.filesHint}</span>
        {form.references.length > 0 && (
          <ul className="skill-files">
            {form.references.map((reference) => (
              <li key={reference.name} className="skill-file">
                <IconFile size={14} />
                <span className="skill-file-name">{reference.name}</span>
                <button
                  type="button"
                  className="icon-btn"
                  aria-label={s.removeFile(reference.name)}
                  title={s.removeFile(reference.name)}
                  onClick={() => set({ references: form.references.filter((r) => r.name !== reference.name) })}
                >
                  <IconX size={14} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <div>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => fileInput.current?.click()}>
            <IconPlus size={14} />
            {s.addFiles}
          </button>
          <input
            ref={fileInput}
            type="file"
            multiple
            accept={REFERENCE_ACCEPT}
            className="visually-hidden"
            tabIndex={-1}
            aria-label={s.addFiles}
            onChange={(e) => void attach(e.currentTarget.files)}
          />
        </div>
      </div>
      {current && <SkillFiles skill={current} onUpdated={onUpdated} />}

      {error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
      <div className="skill-form-actions">
        <button type="button" className="btn btn-ghost" onClick={() => onChange(null)}>
          {s.cancel}
        </button>
        <button type="submit" className="btn btn-primary" disabled={saving}>
          {saving ? s.saving : form.id ? s.save : labels.review}
        </button>
      </div>
    </form>
  );
}
