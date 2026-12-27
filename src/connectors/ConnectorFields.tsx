// The fields of a connector: name, server URL and how to authenticate.
// Secret fields start blank and, when editing, a blank one keeps the saved
// value unless the URL moves to another origin.

import { useId } from "react";
import { useT } from "../i18n";
import { IconX } from "../icons";
import {
  errorFor,
  MAX_NAME_LEN,
  MAX_OAUTH_LEN,
  sameOrigin,
  type AuthKind,
  type ConnectorForm,
  type Invalid,
} from "./types";

export function ConnectorFields({
  form,
  initial,
  errors,
  advanced,
  onAdvanced,
  onChange,
  urlNote = null,
}: {
  form: ConnectorForm;
  /** The form as it was opened: which secrets are saved. */
  initial: ConnectorForm;
  errors: readonly Invalid[];
  /** Whether the advanced OAuth fields show. */
  advanced: boolean;
  onAdvanced: (open: boolean) => void;
  onChange: (patch: Partial<ConnectorForm>) => void;
  /** A remark about the URL that does not block saving. */
  urlNote?: string | null;
}) {
  const noteId = useId();
  const c = useT().connectors;
  const d = c.dialog;
  // Stored secrets belong to the saved URL's origin; elsewhere they are typed again.
  const keeps = initial.id !== null && sameOrigin(initial.url, form.url);
  const keepsBearer = keeps && initial.auth === "bearer";
  const keptHeaders =
    keeps && initial.auth === "headers" ? initial.headers.map((row) => row.name.trim().toLowerCase()) : [];
  const keepsClientSecret =
    keeps &&
    initial.auth === "automatic" &&
    initial.clientSecretSaved &&
    initial.oauthClientId.trim() === form.oauthClientId.trim();

  const setHeader = (index: number, patch: Partial<{ name: string; value: string }>): void => {
    onChange({
      headers: form.headers.map((row, i) => (i === index ? { ...row, ...patch } : row)),
    });
  };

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

  const nameError = fieldError("name");
  const urlError = fieldError("url");
  const bearerError = fieldError("bearer");
  const headersError = fieldError("headers");
  const clientIdError = fieldError("oauth_client_id");
  const clientSecretError = fieldError("oauth_client_secret");
  const scopesError = fieldError("scopes");

  return (
    <>
      <label className="artifact-field">
        <span className="artifact-label">{d.name}</span>
        <input
          className="text-input"
          value={form.name}
          maxLength={MAX_NAME_LEN * 2}
          autoFocus
          onChange={(e) => onChange({ name: e.currentTarget.value })}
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
          aria-describedby={urlNote ? noteId : undefined}
          value={form.url}
          placeholder="https://"
          onChange={(e) => onChange({ url: e.currentTarget.value })}
          aria-invalid={urlError !== null}
        />
        <span className="skill-hint">{d.urlHint}</span>
      </label>
      {urlNote && (
        <p id={noteId} className="plugin-notice" role="note" aria-live="polite">
          {urlNote}
        </p>
      )}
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
              onChange={() => onChange({ auth: option.id })}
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
            onChange={(e) => onChange({ bearer: e.currentTarget.value })}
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
                    onChange({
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
              onChange({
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
        <details className="connector-advanced" open={advanced} onToggle={(e) => onAdvanced(e.currentTarget.open)}>
          <summary>{d.advanced}</summary>
          <label className="artifact-field">
            <span className="artifact-label">{d.oauthClientId}</span>
            <input
              className="text-input"
              autoComplete="off"
              value={form.oauthClientId}
              maxLength={MAX_OAUTH_LEN}
              onChange={(e) => onChange({ oauthClientId: e.currentTarget.value })}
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
                onChange={(e) => onChange({ oauthClientSecret: e.currentTarget.value })}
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
              onChange={(e) => onChange({ scopes: e.currentTarget.value })}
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
    </>
  );
}
