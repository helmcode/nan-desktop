// The Add/Edit connector dialog: name, URL and how to authenticate.
// "Connect" asks the core to test the server and save it; a failed test
// offers "Save anyway". Secret fields start blank and, when editing, a blank
// one keeps the saved value unless the URL moves to another origin. A saved
// connector with automatic authentication that asks to sign in moves to
// step 2, where "Continue in browser" authorizes it. Opened to authorize a
// saved connector, the dialog starts at step 2, and with `startAuthorizing`
// it opens the browser right away. A connector this dialog created is kept
// only once it is authorized: closing the dialog before that deletes it.

import { useId, useState, type FormEvent } from "react";
import { useEscape } from "../escapeLayers";
import { useT, type Strings } from "../i18n";
import { IconX } from "../icons";
import { changeConnectors } from "./api";
import { authorizeMessage, useAuthorize } from "./useAuthorize";
import { useStartOnce } from "./useStartOnce";
import {
  checkForm,
  errorFor,
  MAX_NAME_LEN,
  MAX_OAUTH_LEN,
  sameOrigin,
  toDraft,
  type AuthKind,
  type ConnectorForm,
  type Invalid,
  type SaveOutcome,
  type SaveRequest,
  type TestResult,
} from "./types";

type Phase =
  | { kind: "editing" }
  | { kind: "testing" }
  | { kind: "failed"; test: TestResult }
  | { kind: "error" }
  | { kind: "authorize"; id: string; name: string };

/** What a saved connector says once the dialog closes: its tools when it
 *  connected, nothing otherwise. */
export function savedNotice(c: Strings["connectors"], name: string, test: TestResult): string {
  return test.state === "connected" ? c.connectedNotice(name, c.status.connected(test.tools.length)) : "";
}

export function AddConnectorDialog({
  initial,
  otherNames,
  onSave,
  onSaved,
  onAuthorized,
  onClose,
  authorizeFirst = false,
  startAuthorizing = false,
  canEdit = true,
}: {
  initial: ConnectorForm;
  /** Names of the other visible connectors (for the "taken" check). */
  otherNames: readonly string[];
  onSave: (request: SaveRequest) => Promise<SaveOutcome>;
  onSaved: (name: string, test: TestResult) => void;
  onAuthorized: (name: string) => void;
  onClose: () => void;
  /** Start at step 2 for the saved connector in `initial`. */
  authorizeFirst?: boolean;
  /** With `authorizeFirst`, start authorizing without waiting for "Continue in browser". */
  startAuthorizing?: boolean;
  /** Whether a server that needs an OAuth client ID leads to the form. */
  canEdit?: boolean;
}) {
  const t = useT();
  const c = t.connectors;
  const d = c.dialog;
  const titleId = useId();
  const ledeId = useId();
  const [form, setForm] = useState<ConnectorForm>(initial);
  const [errors, setErrors] = useState<Invalid[]>([]);
  const [phase, setPhase] = useState<Phase>(
    authorizeFirst && initial.id !== null
      ? { kind: "authorize", id: initial.id, name: initial.name }
      : { kind: "editing" },
  );
  const [advanced, setAdvanced] = useState(initial.oauthClientId !== "" || initial.scopes !== "");
  // The name this dialog saved under, which is no longer another connector's.
  const [savedName, setSavedName] = useState<string | null>(null);
  // The connector this dialog created that is not authorized yet.
  const [unfinished, setUnfinished] = useState<string | null>(null);
  const authorize = useAuthorize();
  const editing = initial.id !== null;
  const waiting = authorize.state.kind === "waiting";
  const busy = phase.kind === "testing" || waiting;
  // Stored secrets belong to the saved URL's origin; elsewhere they are typed again.
  const keeps = editing && sameOrigin(initial.url, form.url);
  const keepsBearer = keeps && initial.auth === "bearer";
  const keptHeaders =
    keeps && initial.auth === "headers" ? initial.headers.map((row) => row.name.trim().toLowerCase()) : [];
  const keepsClientSecret =
    keeps &&
    initial.auth === "automatic" &&
    initial.clientSecretSaved &&
    initial.oauthClientId.trim() === form.oauthClientId.trim();
  const others =
    savedName === null ? otherNames : otherNames.filter((name) => name.toLowerCase() !== savedName.toLowerCase());

  const close = (): void => {
    authorize.cancel();
    if (unfinished !== null) {
      void changeConnectors({ kind: "delete", id: unfinished }).catch(() => undefined);
    }
    onClose();
  };

  useEscape(true, (e) => {
    e.preventDefault();
    if (waiting) authorize.cancel();
    else if (!busy) close();
  });

  const update = (patch: Partial<ConnectorForm>): void => {
    setForm((prev) => ({ ...prev, ...patch }));
    if (phase.kind !== "testing") setPhase({ kind: "editing" });
  };

  const setHeader = (index: number, patch: Partial<{ name: string; value: string }>): void => {
    update({
      headers: form.headers.map((row, i) => (i === index ? { ...row, ...patch } : row)),
    });
  };

  const submit = async (force: boolean): Promise<void> => {
    const local = checkForm(form, others);
    setErrors(local);
    if (local.length > 0) return;
    setPhase({ kind: "testing" });
    try {
      const outcome = await onSave({ draft: toDraft(form), force });
      const name = form.name.trim();
      if (outcome.result === "saved" && form.auth === "automatic" && outcome.test.state === "needs_authorization") {
        setForm((prev) => ({ ...prev, id: outcome.id }));
        setSavedName(name);
        if (!editing) setUnfinished(outcome.id);
        authorize.reset();
        setPhase({ kind: "authorize", id: outcome.id, name });
      } else if (outcome.result === "saved") onSaved(name, outcome.test);
      else if (outcome.result === "invalid") {
        setErrors(outcome.errors);
        setPhase({ kind: "editing" });
      } else setPhase({ kind: "failed", test: outcome.test });
    } catch {
      setPhase({ kind: "error" });
    }
  };

  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    void submit(false);
  };

  const continueInBrowser = async (id: string, name: string): Promise<void> => {
    const outcome = await authorize.start(id);
    if (outcome.result === "authorized") {
      setUnfinished(null);
      onAuthorized(name);
    }
    else if (outcome.result === "no_registration" && canEdit) {
      setAdvanced(true);
      setPhase({ kind: "editing" });
    }
  };

  useStartOnce(authorizeFirst && startAuthorizing && initial.id !== null, () => {
    if (initial.id !== null) void continueInBrowser(initial.id, initial.name);
  });

  const authorizeError = authorizeMessage(authorize.state, c.authorize);

  const fieldError = (field: string): string | null => {
    const code = errorFor(errors, field);
    return code ? c.invalid[code] : null;
  };

  const authOptions: Array<{ id: AuthKind; text: string }> = [
    { id: "automatic", text: d.authAutomatic },
    { id: "bearer", text: d.authBearer },
    { id: "headers", text: d.authHeaders },
    { id: "none", text: d.authNone },
  ];

  const failure =
    phase.kind === "failed"
      ? phase.test.state === "needs_authorization"
        ? d.needsAuthorization
        : phase.test.state === "failed"
          ? d.failed(c.reason[phase.test.reason])
          : null
      : null;

  const nameError = fieldError("name");
  const urlError = fieldError("url");
  const bearerError = fieldError("bearer");
  const headersError = fieldError("headers");
  const clientIdError = fieldError("oauth_client_id");
  const clientSecretError = fieldError("oauth_client_secret");
  const scopesError = fieldError("scopes");

  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={() => !busy && close()}>
      <div
        className="modal connector-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={phase.kind === "authorize" ? ledeId : undefined}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="connector-dialog-head">
          <h2 id={titleId}>{phase.kind === "authorize" ? d.authorizeTitle : editing ? d.editTitle : d.addTitle}</h2>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            aria-label={d.cancel}
            onClick={close}
            disabled={phase.kind === "testing"}
          >
            <IconX size={16} />
          </button>
        </div>
        {phase.kind === "authorize" && (
          <div className="connector-form">
            <p id={ledeId}>{d.authorizeLede(phase.name)}</p>
            {waiting && (
              <p className="skills-notice" role="status">
                {c.authorize.waiting}
              </p>
            )}
            {authorizeError && (
              <p className="inline-error" role="alert">
                {authorizeError}
              </p>
            )}
            <div className="modal-actions">
              <button type="button" className="btn btn-ghost" onClick={waiting ? authorize.cancel : close}>
                {d.cancel}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                disabled={waiting}
                autoFocus
                onClick={() => void continueInBrowser(phase.id, phase.name)}
              >
                {d.continueInBrowser}
              </button>
            </div>
          </div>
        )}
        <form className="connector-form" onSubmit={onSubmit} noValidate hidden={phase.kind === "authorize"}>
          <label className="artifact-field">
            <span className="artifact-label">{d.name}</span>
            <input
              className="text-input"
              value={form.name}
              maxLength={MAX_NAME_LEN * 2}
              autoFocus
              onChange={(e) => update({ name: e.currentTarget.value })}
              aria-invalid={nameError !== null}
            />
          </label>
          {nameError && (
            <p className="inline-error" role="alert">
              {nameError}
            </p>
          )}
          <label className="artifact-field">
            <span className="artifact-label">{d.url}</span>
            <input
              className="text-input"
              type="url"
              value={form.url}
              placeholder="https://"
              onChange={(e) => update({ url: e.currentTarget.value })}
              aria-invalid={urlError !== null}
            />
            <span className="skill-hint">{d.urlHint}</span>
          </label>
          {urlError && (
            <p className="inline-error" role="alert">
              {urlError}
            </p>
          )}
          <fieldset className="connector-auth">
            <legend className="artifact-label">{d.auth}</legend>
            {authOptions.map((option) => (
              <label key={option.id} className="connector-auth-option">
                <input
                  type="radio"
                  name="connector-auth"
                  checked={form.auth === option.id}
                  onChange={() => update({ auth: option.id })}
                />
                {option.text}
              </label>
            ))}
          </fieldset>
          {form.auth === "bearer" && (
            <label className="artifact-field">
              <span className="artifact-label">{d.bearer}</span>
              <input
                className="text-input"
                type="password"
                autoComplete="off"
                value={form.bearer}
                placeholder={keepsBearer ? d.keepSecret : ""}
                onChange={(e) => update({ bearer: e.currentTarget.value })}
                aria-invalid={bearerError !== null}
              />
            </label>
          )}
          {form.auth === "bearer" && bearerError && (
            <p className="inline-error" role="alert">
              {bearerError}
            </p>
          )}
          {form.auth === "headers" && (
            <div className="connector-headers">
              {form.headers.map((row, index) => {
                const headerNameError = fieldError(`headers.${index}.name`);
                const headerValueError = fieldError(`headers.${index}.value`);
                const rowError = headerNameError ?? headerValueError;
                return (
                  <div key={index} className="connector-header-row">
                    <input
                      className="text-input"
                      aria-label={d.headerName(index + 1)}
                      placeholder={d.headerNamePlaceholder}
                      value={row.name}
                      aria-invalid={headerNameError !== null}
                      onChange={(e) => setHeader(index, { name: e.currentTarget.value })}
                    />
                    <input
                      className="text-input"
                      type="password"
                      autoComplete="off"
                      aria-label={d.headerValue(index + 1)}
                      value={row.value}
                      aria-invalid={headerValueError !== null}
                      placeholder={keptHeaders.includes(row.name.trim().toLowerCase()) ? d.keepSecret : d.headerValuePlaceholder}
                      onChange={(e) => setHeader(index, { value: e.currentTarget.value })}
                    />
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      aria-label={d.removeHeader(index + 1)}
                      onClick={() =>
                        update({
                          headers: form.headers.filter((_, i) => i !== index),
                        })
                      }
                    >
                      <IconX size={14} />
                    </button>
                    {rowError && (
                      <p className="inline-error connector-header-error" role="alert">
                        {rowError}
                      </p>
                    )}
                  </div>
                );
              })}
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() =>
                  update({
                    headers: [...form.headers, { name: "", value: "" }],
                  })
                }
              >
                {d.addHeader}
              </button>
              {headersError && (
                <p className="inline-error" role="alert">
                  {headersError}
                </p>
              )}
            </div>
          )}
          {form.auth === "automatic" && (
            <details className="connector-advanced" open={advanced} onToggle={(e) => setAdvanced(e.currentTarget.open)}>
              <summary>{d.advanced}</summary>
              <label className="artifact-field">
                <span className="artifact-label">{d.oauthClientId}</span>
                <input
                  className="text-input"
                  autoComplete="off"
                  value={form.oauthClientId}
                  maxLength={MAX_OAUTH_LEN}
                  onChange={(e) => update({ oauthClientId: e.currentTarget.value })}
                  aria-invalid={clientIdError !== null}
                />
                <span className="skill-hint">{d.oauthClientIdHint}</span>
              </label>
              {clientIdError && (
                <p className="inline-error" role="alert">
                  {clientIdError}
                </p>
              )}
              {form.personal && (
                <label className="artifact-field">
                  <span className="artifact-label">{d.oauthClientSecret}</span>
                  <input
                    className="text-input"
                    type="password"
                    autoComplete="off"
                    value={form.oauthClientSecret}
                    maxLength={MAX_OAUTH_LEN}
                    placeholder={keepsClientSecret ? d.keepSecret : ""}
                    onChange={(e) => update({ oauthClientSecret: e.currentTarget.value })}
                    aria-invalid={clientSecretError !== null}
                  />
                </label>
              )}
              {clientSecretError && (
                <p className="inline-error" role="alert">
                  {clientSecretError}
                </p>
              )}
              <label className="artifact-field">
                <span className="artifact-label">{d.scopes}</span>
                <input
                  className="text-input"
                  autoComplete="off"
                  value={form.scopes}
                  maxLength={MAX_OAUTH_LEN}
                  onChange={(e) => update({ scopes: e.currentTarget.value })}
                  aria-invalid={scopesError !== null}
                />
                <span className="skill-hint">{d.scopesHint}</span>
              </label>
              {scopesError && (
                <p className="inline-error" role="alert">
                  {scopesError}
                </p>
              )}
            </details>
          )}
          {phase.kind === "testing" && (
            <p className="skills-notice" role="status">
              {d.testing}
            </p>
          )}
          {phase.kind === "editing" && authorizeError && (
            <p className="inline-error" role="alert">
              {authorizeError}
            </p>
          )}
          {failure && (
            <p className="inline-error" role="alert">
              {failure}
            </p>
          )}
          {phase.kind === "error" && (
            <p className="inline-error" role="alert">
              {d.saveFailed}
            </p>
          )}
          <div className="modal-actions">
            <button type="button" className="btn btn-ghost" onClick={close} disabled={busy}>
              {d.cancel}
            </button>
            {phase.kind === "failed" && (
              <button type="button" className="btn btn-secondary" onClick={() => void submit(true)}>
                {d.saveAnyway}
              </button>
            )}
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {d.connect}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
