import { useState } from "react";
import { useT } from "../i18n";
import { useProjectLibrary } from "../projects/ProjectProvider";
import type { ChatCandidate } from "./api";
import { InstallPreview } from "./InstallPreview";
import { useInstallStrings } from "./installStrings";
import { skillErrorText, type Skill, type SkillInput } from "./skills";
import { useInstallDraft, useSelectionStillCurrent } from "./useInstallDraft";

type Source = { candidate: ChatCandidate; input?: never } | { input: SkillInput; candidate?: never };

export type ChatInstallProps = Source & {
  conversationId: number;
  activeProjectId: string | null;
  selectedGrantId: string | null;
  activeSkillTitle: string | null;
  onInstalled: (skill: Skill, projectId: string | null, use: boolean) => void;
  onEdit?: () => void;
  onDismiss?: () => void;
};

/** A suggestion is inert until the user asks the core to prepare the preview.
 * Each card owns its proposal and feedback for this chat and account only. */
export function ChatInstall(props: ChatInstallProps) {
  const scope = useProjectLibrary()?.key;
  const key = JSON.stringify([scope, props.conversationId, props.candidate ?? props.input]);
  return <InstallCard key={key} {...props} />;
}

function InstallCard({
  candidate, input, conversationId, activeProjectId, selectedGrantId, activeSkillTitle, onInstalled, onEdit, onDismiss,
}: ChatInstallProps) {
  const t = useT();
  const s = useInstallStrings();
  const install = useInstallDraft();
  const [restoreFocus, setRestoreFocus] = useState(false);
  const canStillSelect = useSelectionStillCurrent(activeProjectId, selectedGrantId, activeSkillTitle);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [success, setSuccess] = useState<{ title: string; selected: boolean } | null>(null);

  async function review() {
    if (busy) return;
    setRestoreFocus(false);
    setBusy(true);
    setFailure("");
    try {
      await install.prepare(candidate ? {
        source: "chat", conversation_id: conversationId, message_id: candidate.message_id, path: candidate.path,
      } : { source: "form", conversation_id: conversationId, input });
    } catch (reason) {
      const error = input ? skillErrorText(t, reason) : s.prepareError;
      setFailure(error === t.skills.errors.generic ? s.prepareError : error);
    } finally {
      setBusy(false);
    }
  }

  if (install.draft) {
    return <InstallPreview key={install.draft.draft_id} draft={install.draft}
      activeProjectId={activeProjectId} initialConnected={false}
      chat={{ conversationId, selectedGrantId, activeSkillTitle }} onCancel={() => {
        setRestoreFocus(true);
        install.cancel();
      }}
      onInstalled={(skill, destination, use) => {
        if (!install.finish()) return;
        const selected = use && canStillSelect(destination);
        setSuccess({ title: skill.title, selected });
        onInstalled(skill, destination, selected);
      }} />;
  }

  return <div className="skill-chat-install">
    {success ? <p role="status">{success.selected ? s.savedHere(success.title) : s.saved(success.title)}</p> :
      input && <div><strong>{input.title}</strong><p>{input.description}</p></div>}
    {failure && <p className="inline-error" role="alert">{failure}</p>}
    <div className="skill-scope-options">
      {!success && <button type="button" className="btn btn-primary btn-sm" disabled={busy}
        aria-busy={busy} autoFocus={restoreFocus} onClick={() => void review()}>
        {busy ? s.preparing : s.reviewChat}
      </button>}
      {!success && onEdit && <button type="button" className="btn btn-secondary btn-sm"
        disabled={busy} onClick={onEdit}>{s.edit}</button>}
      {onDismiss && <button type="button" className="btn btn-ghost btn-sm"
        disabled={busy} onClick={onDismiss}>{s.dismiss}</button>}
    </div>
  </div>;
}
