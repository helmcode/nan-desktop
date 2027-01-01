// What an MCP server asks the user during a tool call: a form to fill in or
// a page to open. The app names who asks above it; here the texts are the
// server's, so none of them is a link and the address is always whole.

import { useId, useState, type FormEvent, type ReactNode } from "react";
import type { ServerAnswer, ServerField, ServerQuestion as Question } from "../permissions/serverQuestion";
import { useT } from "../i18n";
import { Markdown } from "../Markdown";
import { buttonsField, firstDrafts, readForm, type Draft, type FieldProblem } from "../permissions/serverForm";

type Form = Question & { kind: "form" };
type Page = Exclude<Question, Form>;

interface Props<Q extends Question> {
  question: Q;
  sending: boolean;
  /// `label`: the option picked, when the answer was one.
  onAnswer: (answer: ServerAnswer, label?: string) => void;
  /// Close the question without an answer, which ends the call.
  onCancel: () => void;
}

const EMPTY: ServerAnswer = { action: "accept", content: {} };
const DECLINE: ServerAnswer = { action: "decline" };

function Message({ text }: { text: string }) {
  const t = useT();
  return (
    <div className="server-question-message" role="region" aria-label={t.serverQuestion.message} tabIndex={0}>
      <Markdown text={text} plainLinks />
    </div>
  );
}

function Actions({ sending, children }: { sending: boolean; children: ReactNode }) {
  const t = useT();
  return (
    <div className="approval-actions">
      {sending ? (
        <span className="approval-sending" role="status">
          {t.approval.sending}
        </span>
      ) : (
        children
      )}
    </div>
  );
}

function Cancel({ onCancel }: { onCancel: () => void }) {
  const t = useT();
  return (
    <button type="button" className="btn btn-ghost btn-sm" onClick={onCancel}>
      {t.serverQuestion.cancel}
    </button>
  );
}

function Decline({ onAnswer }: { onAnswer: (answer: ServerAnswer) => void }) {
  const t = useT();
  return (
    <button type="button" className="btn btn-secondary btn-sm" onClick={() => onAnswer(DECLINE)}>
      {t.serverQuestion.decline}
    </button>
  );
}

const TEXT_TYPES = { email: "email", uri: "url", date: "date", "date-time": "datetime-local" } as const;

function FieldRow({
  field,
  draft,
  problem,
  onChange,
}: {
  field: ServerField;
  draft: Draft | undefined;
  problem: FieldProblem | undefined;
  onChange: (draft: Draft) => void;
}) {
  const t = useT();
  const id = useId();
  const title = field.title ?? field.name;
  const label = field.required || field.input === "toggle" ? title : t.serverQuestion.optional(title);
  const notes = [field.description ? `${id}-note` : "", problem ? `${id}-problem` : ""].filter(Boolean).join(" ");
  const common = {
    id,
    "aria-describedby": notes || undefined,
    "aria-invalid": problem ? true : undefined,
  };
  const text = typeof draft === "string" ? draft : "";
  const after = (
    <>
      {field.description && (
        <span className="approval-detail" id={`${id}-note`}>
          {field.description}
        </span>
      )}
      {problem && (
        <span className="approval-error" id={`${id}-problem`} role="alert">
          {t.serverQuestion.problem(problem)}
        </span>
      )}
    </>
  );

  if (field.input === "toggle") {
    return (
      <div className="server-question-field">
        <label className="server-question-option">
          <input {...common} type="checkbox" checked={draft === true} onChange={(e) => onChange(e.target.checked)} />
          <span>{label}</span>
        </label>
        {after}
      </div>
    );
  }
  if (field.input === "many") {
    const picked = Array.isArray(draft) ? draft : [];
    const toggle = (value: string, on: boolean): void =>
      onChange(field.options.map((o) => o.value).filter((v) => (v === value ? on : picked.includes(v))));
    return (
      <fieldset className="server-question-field" aria-describedby={notes || undefined}>
        <legend>{label}</legend>
        <div className="server-question-options">
          {field.options.map((option) => (
            <label key={option.value} className="server-question-option">
              <input
                type="checkbox"
                checked={picked.includes(option.value)}
                onChange={(e) => toggle(option.value, e.target.checked)}
              />
              <span>{option.label}</span>
            </label>
          ))}
        </div>
        {after}
      </fieldset>
    );
  }
  let control: ReactNode;
  if (field.input === "one") {
    control = (
      <select {...common} className="text-input" value={text} onChange={(e) => onChange(e.target.value)}>
        <option value="">{t.serverQuestion.pick}</option>
        {field.options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    );
  } else if (field.input === "text" && !field.format && ((field.max ?? 0) > 200 || field.default?.includes("\n"))) {
    control = (
      <textarea {...common} className="text-input" rows={4} value={text} onChange={(e) => onChange(e.target.value)} />
    );
  } else {
    const type = field.input === "text" && field.format ? TEXT_TYPES[field.format] : "text";
    control = (
      <input
        {...common}
        className="text-input"
        type={type}
        inputMode={field.input === "number" ? (field.integer ? "numeric" : "decimal") : undefined}
        autoComplete="off"
        value={text}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  }
  return (
    <div className="server-question-field">
      <label htmlFor={id}>{label}</label>
      {control}
      {after}
    </div>
  );
}

function FormQuestion({ question, sending, onAnswer, onCancel }: Props<Form>) {
  const t = useT();
  const { fields, message } = question;
  const [drafts, setDrafts] = useState(() => firstDrafts(fields));
  const [problems, setProblems] = useState<Record<string, FieldProblem>>({});
  const buttons = buttonsField(fields);

  const submit = (event: FormEvent): void => {
    event.preventDefault();
    if (sending) return;
    const result = readForm(fields, drafts);
    setProblems("problems" in result ? result.problems : {});
    if ("content" in result) onAnswer({ action: "accept", content: result.content });
  };

  if (buttons) {
    return (
      <div className="server-question">
        <Message text={message} />
        {buttons.title && <strong className="server-question-title">{buttons.title}</strong>}
        {buttons.description && <span className="approval-detail">{buttons.description}</span>}
        <Actions sending={sending}>
          <Cancel onCancel={onCancel} />
          {buttons.options.map((option) => (
            <button
              key={option.value}
              type="button"
              className="btn btn-secondary btn-sm approval-choice"
              onClick={() => onAnswer({ action: "accept", content: { [buttons.name]: option.value } }, option.label)}
            >
              {option.label}
            </button>
          ))}
        </Actions>
      </div>
    );
  }
  return (
    <form className="server-question" onSubmit={submit} noValidate>
      <Message text={message} />
      {fields.length > 0 && (
        <fieldset className="server-question-fields" disabled={sending}>
          {fields.map((field) => (
            <FieldRow
              key={field.name}
              field={field}
              draft={drafts[field.name]}
              problem={problems[field.name]}
              onChange={(draft) => setDrafts((all) => ({ ...all, [field.name]: draft }))}
            />
          ))}
        </fieldset>
      )}
      {fields.some((field) => field.input === "text") && (
        <span className="approval-detail">{t.serverQuestion.noSecrets}</span>
      )}
      <Actions sending={sending}>
        <Cancel onCancel={onCancel} />
        <Decline onAnswer={onAnswer} />
        <button type="submit" className="btn btn-primary btn-sm">
          {fields.length > 0 ? t.serverQuestion.send : t.serverQuestion.accept}
        </button>
      </Actions>
    </form>
  );
}

/// The whole address as text, with the site it belongs to standing out.
function Address({ url, host }: { url: string; host: string }) {
  const at = url.indexOf(host, url.indexOf("://") + 3);
  return (
    <code className="server-question-address">
      {at < 0 ? (
        url
      ) : (
        <>
          {url.slice(0, at)}
          <strong>{host}</strong>
          {url.slice(at + host.length)}
        </>
      )}
    </code>
  );
}

function PageQuestion({ question, sending, onAnswer, onCancel }: Props<Page>) {
  const t = useT();
  const opened = question.kind === "opened";
  return (
    <div className="server-question">
      {!opened && <Message text={question.message} />}
      {opened && <span className="approval-detail">{t.serverQuestion.openedHelp}</span>}
      <Address url={question.url} host={question.host} />
      {!opened && question.encoded_host && (
        <span className="server-question-warning" role="note">
          {t.serverQuestion.encodedHost}
        </span>
      )}
      <Actions sending={sending}>
        <Cancel onCancel={onCancel} />
        {!opened && <Decline onAnswer={onAnswer} />}
        <button type="button" className="btn btn-primary btn-sm" onClick={() => onAnswer(EMPTY)}>
          {opened ? t.serverQuestion.done : t.serverQuestion.open}
        </button>
      </Actions>
    </div>
  );
}

export function ServerQuestion({ question, ...rest }: Props<Question>) {
  return question.kind === "form" ? (
    <FormQuestion question={question} {...rest} />
  ) : (
    <PageQuestion question={question} {...rest} />
  );
}
