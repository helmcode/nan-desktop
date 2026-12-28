// "Send feedback" modal (FEEDBACK.md 4.7, phase F3): type, message and up to
// 5 screenshots (pasted, dropped on the window or picked). Nothing else is
// sent: no conversation, no file path, no telemetry. The core sends it to
// the active account's backend; a sent report closes the modal and the app
// shows its own, localized thank-you as a toast (server text is never shown). The draft lives in the app, so
// closing the modal keeps it; only a sent report clears it.
//
// Thumbnails are drawn on a canvas from the bytes (createImageBitmap): the
// app's CSP allows no data: or blob: images, and screenshots never touch the
// disk.

import { useCallback, useEffect, useId, useRef, useState, type ClipboardEvent, type FormEvent } from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconImage, IconX } from "../icons";
import {
  FEEDBACK_TYPES,
  MAX_MESSAGE_CHARS,
  MAX_SHOTS,
  SHOT_TYPES,
  addShots,
  asFeedbackError,
  clipboardFiles,
  dropProblem,
  feedbackErrorText,
  messageLength,
  messageProblem,
  onFeedbackDropped,
  sendFeedback,
  setFeedbackAccepting,
  shotBlob,
  shotFromCore,
  shotFromFile,
  shotProblemText,
  type FeedbackDraft,
  type FeedbackError,
  type FeedbackType,
  type Shot,
  type ShotProblem,
} from "./feedback";

const THUMB_W = 144;
const THUMB_H = 96;

function ShotThumb({ shot, label, expanded }: { shot: Shot; label: string; expanded: boolean }) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  useEffect(() => {
    if (typeof createImageBitmap !== "function") return;
    let alive = true;
    createImageBitmap(shotBlob(shot))
      .then((bitmap) => {
        const canvas = ref.current;
        const ctx = alive && canvas ? canvas.getContext("2d") : null;
        if (ctx && canvas) {
          // Fit the whole screenshot so even content near the edges can be checked.
          const scale = Math.min(canvas.width / bitmap.width, canvas.height / bitmap.height);
          const w = bitmap.width * scale;
          const h = bitmap.height * scale;
          ctx.drawImage(bitmap, (canvas.width - w) / 2, (canvas.height - h) / 2, w, h);
        }
        bitmap.close();
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [shot, expanded]);
  return <canvas ref={ref} className="feedback-thumb" width={expanded ? 1280 : THUMB_W} height={expanded ? 960 : THUMB_H} role="img" aria-label={label} />;
}

export function FeedbackModal({
  draft,
  onDraftChange,
  page,
  onClose,
  onSent,
}: {
  draft: FeedbackDraft;
  onDraftChange: (draft: FeedbackDraft) => void;
  /** The coarse app view the modal was opened from ("/chat", "/settings/memory"...). */
  page: string;
  onClose: () => void;
  /** The report was accepted (the app shows its localized thank-you). */
  onSent: () => void;
}) {
  const t = useT();
  const f = t.feedback;
  const titleId = useId();
  const typeRef = useRef<HTMLSelectElement | null>(null);
  const messageRef = useRef<HTMLTextAreaElement | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const addRef = useRef<HTMLButtonElement | null>(null);
  const sendRef = useRef<HTMLButtonElement | null>(null);
  const shotsListRef = useRef<HTMLUListElement | null>(null);
  // Index whose remove button takes focus after a keyboard removal (-1: the
  // tray is empty, focus "Add screenshot").
  const focusAfterRemove = useRef<number | null>(null);
  const [type, setType] = useState<FeedbackType | "">(draft.type);
  const [message, setMessage] = useState(draft.message);
  const [review, setReview] = useState<number | null>(null);
  const [shots, setShots] = useState<Shot[]>(draft.shots);
  // Written by every setter so two drops in one tick see each other.
  const shotsRef = useRef<Shot[]>(draft.shots);
  const [shotProblem, setShotProblem] = useState<ShotProblem | null>(null);
  const [fieldErrors, setFieldErrors] = useState<{ type?: string; message?: string }>({});
  const [sendError, setSendError] = useState<FeedbackError | null>(null);
  const [sending, setSending] = useState(false);

  // Keep the app's draft current (closing keeps it).
  useEffect(() => {
    onDraftChange({ type, message, shots });
  }, [type, message, shots, onDraftChange]);

  // Focus starts on the type and goes back to what opened the modal.
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    (type ? messageRef.current : typeRef.current)?.focus();
    return () => {
      if (opener && opener.isConnected) opener.focus();
    };
    // Mount only: the opener is whatever had focus when the modal opened.
  }, []);

  useEscape(true, (e) => {
    e.preventDefault();
    if (!sending) onClose();
  });

  const takeShots = useCallback((incoming: readonly (Shot | ShotProblem)[]): void => {
    if (incoming.length === 0) return;
    const result = addShots(shotsRef.current, incoming);
    shotsRef.current = result.shots;
    setShots(result.shots);
    setShotProblem(result.problem);
  }, []);

  // Files dropped on the window go to this modal while it is open (the core
  // reads them from the native drop; no path ever reaches this side).
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let alive = true;
    void setFeedbackAccepting(true).catch(() => undefined);
    void onFeedbackDropped((outcome) => {
      takeShots([...outcome.images.map(shotFromCore), ...outcome.rejected.map(dropProblem)]);
    })
      .then((fn) => {
        if (alive) unlisten = fn;
        else fn();
      })
      .catch(() => undefined);
    return () => {
      alive = false;
      unlisten?.();
      void setFeedbackAccepting(false).catch(() => undefined);
    };
  }, [takeShots]);

  const addFiles = async (files: readonly File[]): Promise<void> => {
    if (files.length === 0) return;
    // Past the cap there is nothing to read: say so right away.
    const room = MAX_SHOTS - shotsRef.current.length;
    const read = await Promise.all(files.slice(0, Math.max(room, 0)).map(shotFromFile));
    takeShots(files.length > room ? [...read, "too_many"] : read);
  };

  const onPaste = (e: ClipboardEvent<HTMLDivElement>): void => {
    const files = clipboardFiles(e.clipboardData);
    if (files.length === 0) return; // a text paste goes to the field
    e.preventDefault();
    void addFiles(files);
  };

  const removeShot = (id: number): void => {
    if (review === id) setReview(null);
    const index = shotsRef.current.findIndex((shot) => shot.id === id);
    const next = shotsRef.current.filter((shot) => shot.id !== id);
    shotsRef.current = next;
    // The next thumbnail's remove button (or the previous one at the end),
    // or "Add screenshot" once the tray is empty: focus never drops to body.
    focusAfterRemove.current = next.length === 0 ? -1 : Math.min(index, next.length - 1);
    setShots(next);
    setShotProblem(null);
  };

  useEffect(() => {
    const target = focusAfterRemove.current;
    // A remove click can arrive before the paste effect runs. Only the
    // commit with the current thumbnails may consume the focus request.
    if (target === null || shots !== shotsRef.current) return;
    focusAfterRemove.current = null;
    if (target < 0) {
      addRef.current?.focus();
      return;
    }
    shotsListRef.current?.querySelectorAll<HTMLButtonElement>(".feedback-shot-remove")[target]?.focus();
  }, [shots]);

  const pickFiles = (): void => {
    if (shotsRef.current.length >= MAX_SHOTS) {
      setShotProblem("too_many");
      return;
    }
    fileRef.current?.click();
  };

  const submit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    if (sending) return;
    const errors: { type?: string; message?: string } = {};
    if (!type) errors.type = f.typeRequired;
    const problem = messageProblem(message);
    if (problem === "empty") errors.message = f.messageRequired;
    if (problem === "too_long") errors.message = f.messageTooLong(MAX_MESSAGE_CHARS);
    setFieldErrors(errors);
    setSendError(null);
    if (errors.type) {
      typeRef.current?.focus();
      return;
    }
    if (errors.message) {
      messageRef.current?.focus();
      return;
    }
    setSending(true);
    try {
      await sendFeedback({ type: type as FeedbackType, message, page, shots: shotsRef.current });
      onSent();
    } catch (err) {
      setSendError(asFeedbackError(err));
      setSending(false);
    }
  };

  // A failed send puts the keyboard back on Send (the button was disabled
  // while sending, so focus had nowhere to stay).
  useEffect(() => {
    if (sendError && !sending) sendRef.current?.focus();
  }, [sendError, sending]);

  const used = messageLength(message);
  const full = shots.length >= MAX_SHOTS;
  const soft = sendError?.kind === "rate_limited";

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onMouseDown={() => {
        if (!sending) onClose();
      }}
    >
      <div
        className="modal feedback-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onMouseDown={(e) => e.stopPropagation()}
        onPaste={onPaste}
      >
        <div className="feedback-head">
          <h2 id={titleId}>{f.title}</h2>
          <button
            type="button"
            className="feedback-close"
            aria-label={f.close}
            onClick={onClose}
            disabled={sending}
          >
            <IconX size={14} />
          </button>
        </div>
        <p className="skills-notice">{f.lede}</p>
        <form className="feedback-form" onSubmit={(e) => void submit(e)} noValidate>
          <label className="artifact-field">
            <span className="artifact-label">{f.typeLabel}</span>
            <select
              ref={typeRef}
              className="text-input"
              value={type}
              aria-invalid={fieldErrors.type ? true : undefined}
              onChange={(e) => {
                setType(e.target.value as FeedbackType);
                setFieldErrors((prev) => ({ ...prev, type: undefined }));
              }}
              disabled={sending}
            >
              <option value="" disabled>
                {f.typePlaceholder}
              </option>
              {FEEDBACK_TYPES.map((id) => (
                <option key={id} value={id}>
                  {f.types[id]}
                </option>
              ))}
            </select>
          </label>
          {fieldErrors.type && (
            <p className="inline-error" role="alert">
              {fieldErrors.type}
            </p>
          )}
          <label className="artifact-field">
            <span className="feedback-label-row">
              <span className="artifact-label">{f.messageLabel}</span>
              <span className={`skill-hint${used > MAX_MESSAGE_CHARS ? " feedback-over" : ""}`} aria-hidden="true">
                {f.counter(used, MAX_MESSAGE_CHARS)}
              </span>
            </span>
            <textarea
              ref={messageRef}
              className="text-input feedback-message"
              value={message}
              placeholder={f.messagePlaceholder}
              aria-invalid={fieldErrors.message ? true : undefined}
              onChange={(e) => {
                setMessage(e.target.value);
                setFieldErrors((prev) => ({ ...prev, message: undefined }));
              }}
              disabled={sending}
              rows={6}
            />
          </label>
          {fieldErrors.message && (
            <p className="inline-error" role="alert">
              {fieldErrors.message}
            </p>
          )}
          <div className="artifact-field">
            <span className="artifact-label">{f.shotsLabel}</span>
            <span className="skill-hint">{f.shotsHint(MAX_SHOTS)}</span>
            {shots.length > 0 && <span className="skill-hint">{f.reviewHint}</span>}
            {shots.length > 0 && (
              <ul ref={shotsListRef} className="feedback-shots" aria-label={f.shotsLabel}>
                {shots.map((shot, index) => (
                  <li key={shot.id} className="feedback-shot" data-expanded={review === shot.id}>
                    <button className="feedback-review" type="button" aria-label={f.reviewShot(index + 1)}
                      aria-expanded={review === shot.id} onClick={() => setReview(review === shot.id ? null : shot.id)}>
                      <ShotThumb shot={shot} label={f.shotAlt(index + 1)} expanded={review === shot.id} />
                    </button>
                    <button
                      type="button"
                      className="feedback-shot-remove"
                      aria-label={f.removeShot(index + 1)}
                      onClick={() => removeShot(shot.id)}
                      disabled={sending}
                    >
                      <IconX size={12} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <div>
              <button
                ref={addRef}
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={pickFiles}
                aria-disabled={full || undefined}
                disabled={sending}
              >
                <IconImage size={14} /> {f.addShot} ({shots.length}/{MAX_SHOTS})
              </button>
              <input
                ref={fileRef}
                type="file"
                accept={SHOT_TYPES.join(",")}
                multiple
                hidden
                data-testid="feedback-file-input"
                onChange={(e) => {
                  const input = e.target;
                  const files = Array.from(input.files ?? []);
                  // Cleared only once read: some engines stop serving a
                  // picked file's bytes when the input is reset.
                  void addFiles(files).finally(() => {
                    input.value = "";
                  });
                }}
              />
            </div>
            {shotProblem && (
              <p className="inline-error" role="alert" data-testid="feedback-shot-problem">
                {shotProblemText(t, shotProblem)}
              </p>
            )}
          </div>
          {sendError && (
            <p className={soft ? "skills-notice feedback-soft" : "inline-error"} role="alert" data-testid="feedback-error">
              {feedbackErrorText(t, sendError)}
            </p>
          )}
          <div className="modal-actions">
            <button type="button" className="btn btn-ghost" onClick={onClose} disabled={sending}>
              {t.app.cancel}
            </button>
            <button ref={sendRef} type="submit" className="btn btn-primary" disabled={sending}>
              {sending ? f.sending : f.send}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
