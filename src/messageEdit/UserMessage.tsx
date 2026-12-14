// A message the user sent: its attachments and its text in the bubble, and
// under it Copy and Edit (shown on hover and keyboard focus; Edit is hidden
// while a reply runs), or the edit box while this message is being edited.

import { useT } from "../i18n";
import { MessageAttachments } from "../components/Attachments";
import type { SaveImageResult } from "../components/useSaveImage";
import { IconCheck, IconCopy, IconPencil } from "../icons";
import type { ChatMessageRow } from "../types";
import { canEditRow } from "./editDraft";
import { EditBox } from "./EditBox";
import { useCopyText } from "./useCopyText";
import type { MessageEdit } from "./useMessageEdit";

export function UserMessage({
  message,
  edit,
  onEditImage,
  onImageSaved,
}: {
  message: ChatMessageRow;
  edit: MessageEdit;
  /// Start an image edit from an attached image.
  onEditImage?: (path: string, name: string) => void;
  onImageSaved: (result: SaveImageResult) => void;
}) {
  const t = useT();
  const { copied, copy } = useCopyText(message.content);
  if (edit.draft && edit.draft.messageId === message.id) return <EditBox draft={edit.draft} edit={edit} />;
  const editable = !edit.busy && canEditRow(message);
  const copyable = message.content.trim().length > 0;
  return (
    <div className="msg-user-turn">
      <article className="msg msg-user">
        {message.attachments && message.attachments.length > 0 && (
          <MessageAttachments attachments={message.attachments} onEdit={onEditImage} onSaved={onImageSaved} />
        )}
        {copyable && <p className="msg-user-text">{message.content}</p>}
      </article>
      {(copyable || editable) && (
        <div className="msg-user-actions">
          {copyable && (
            <button
              type="button"
              className="msg-user-action"
              aria-label={copied ? t.chat.copied : t.messageEdit.copyLabel}
              title={copied ? t.chat.copied : t.chat.copy}
              onClick={() => void copy()}
            >
              {copied ? <IconCheck size={15} /> : <IconCopy size={15} />}
            </button>
          )}
          {editable && (
            <button
              type="button"
              className="msg-user-action"
              aria-label={t.messageEdit.editLabel}
              title={t.messageEdit.edit}
              autoFocus={edit.returnTo === message.id}
              onClick={() => edit.start(message)}
            >
              <IconPencil size={15} />
            </button>
          )}
        </div>
      )}
    </div>
  );
}
