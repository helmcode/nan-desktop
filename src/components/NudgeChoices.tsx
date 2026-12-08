// The shared parts of the allow suggestions in the chat: the line shown
// once access was granted, the "always" / "only this session" buttons and
// the dismiss button.

import type { NudgeScope } from "../chat/allowNudge";
import { useT } from "../i18n";
import { IconCheck, IconX } from "../icons";

export function GrantedLine({ text }: { text: string }) {
  return (
    <div className="approval-line granted" role="status">
      <IconCheck size={14} />
      <span className="approval-line-text">{text}</span>
    </div>
  );
}

export function ScopeButtons({
  disabled = false,
  onChoose,
}: {
  disabled?: boolean;
  onChoose: (scope: NudgeScope) => void;
}) {
  const t = useT();
  return (
    <>
      <button type="button" className="btn btn-primary btn-sm" disabled={disabled} onClick={() => onChoose("always")}>
        {t.nudge.always}
      </button>
      <button type="button" className="btn btn-secondary btn-sm" disabled={disabled} onClick={() => onChoose("session")}>
        {t.nudge.session}
      </button>
    </>
  );
}

export function DismissButton({ onDismiss }: { onDismiss: () => void }) {
  const t = useT();
  return (
    <button type="button" className="icon-btn" aria-label={t.nudge.dismiss} title={t.nudge.dismiss} onClick={onDismiss}>
      <IconX size={15} />
    </button>
  );
}
