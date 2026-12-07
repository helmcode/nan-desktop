// A sent message being edited: its attachments as removable chips, the
// text, the paperclip, Cancel and Send. Enter sends, Shift+Enter adds a
// line, Esc cancels.

import { useRef } from "react";
import { useT } from "../i18n";
import type { Strings } from "../i18n/en";
import { AttachmentTray, attachProblemText } from "../components/Attachments";
import { useAutoGrow } from "../composer/useAutoGrow";
import { IconPaperclip } from "../icons";
import { shownAsPending, type EditDraft, type EditProblem } from "./editDraft";
import type { MessageEdit } from "./useMessageEdit";
import "./messageEdit.css";

function problemText(t: Strings, problem: EditProblem): string {
  if (problem.kind === "attach") return attachProblemText(t, problem);
  return t.messageEdit.errors[problem.kind];
}

export function EditBox({ draft, edit }: { draft: EditDraft; edit: MessageEdit }) {
  const t = useT();
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  useAutoGrow(inputRef, draft.text);
  const locked = edit.sending;
  const gone = edit.problem?.kind === "gone";
  return (
    <div
      className="msg msg-user msg-edit"
      role="group"
      aria-label={t.messageEdit.label}
      onKeyDown={(e) => {
        if (e.key !== "Escape" || e.defaultPrevented || e.nativeEvent.isComposing || locked) return;
        e.preventDefault();
        edit.cancel();
      }}
    >
      <AttachmentTray
        items={shownAsPending(draft)}
        onRemove={edit.remove}
        onFocusComposer={() => inputRef.current?.focus()}
        disabled={locked}
      />
      <textarea
        ref={inputRef}
        className="msg-edit-input"
        aria-label={t.messageEdit.inputLabel}
        value={draft.text}
        readOnly={locked}
        autoFocus
        onFocus={(e) => {
          const end = e.currentTarget.value.length;
          e.currentTarget.setSelectionRange(end, end);
        }}
        onChange={(e) => edit.setText(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
          e.preventDefault();
          if (!locked) void edit.submit();
        }}
      />
      {edit.problem && (
        <p className="msg-edit-problem" role="alert">
          {problemText(t, edit.problem)}
        </p>
      )}
      <div className="msg-edit-bar">
        <button
          type="button"
          className="msg-edit-attach"
          aria-label={t.attachments.attach}
          title={t.attachments.attach}
          disabled={locked || gone}
          onClick={() => void edit.pick()}
        >
          <IconPaperclip size={16} />
        </button>
        <button type="button" className="btn btn-ghost" disabled={locked} onClick={edit.cancel}>
          {t.app.cancel}
        </button>
        <button type="button" className="btn btn-primary" disabled={!edit.canSend} onClick={() => void edit.submit()}>
          {t.messageEdit.send}
        </button>
      </div>
    </div>
  );
}
