// Add a connector to a plugin, from the catalog or by hand, or edit one it
// has. The core connects once before saving; a connector that does not
// connect can be kept anyway. Authorizing comes after the dialog closes.

import { useState, type FormEvent } from "react";
import { catalogForm, type CatalogEntry } from "../connectors/catalog";
import { ConnectorFields } from "../connectors/ConnectorFields";
import { checkForm, EMPTY_FORM, toDraft, type ConnectorForm, type Invalid, type TestResult } from "../connectors/types";
import { useT } from "../i18n";
import { Dialog } from "./Dialog";
import { Editable } from "./Editable";
import { testFailureText } from "./errors";
import { ServiceList } from "./ServiceList";
import { usePluginStrings } from "./strings";
import { Tabs } from "./Tabs";
import type { ConnectorSaved } from "./types";

type Failure = { kind: "test"; test: TestResult } | { kind: "refused"; error: unknown };

export function ConnectorDialog({
  initial = null,
  needsClient = false,
  others,
  usedBy,
  onSave,
  onSaved,
  errorText,
  onClose,
}: {
  /** The connector to edit; without it, the dialog adds one. */
  initial?: ConnectorForm | null;
  /** Its server asked for an OAuth client ID. */
  needsClient?: boolean;
  /** The names of the plugin's other connectors. */
  others: readonly string[];
  /** The name of another plugin that uses this address. */
  usedBy: (url: string) => string | null;
  onSave: (form: ConnectorForm, force: boolean) => Promise<ConnectorSaved>;
  onSaved: (id: string, needsAuthorization: boolean) => void;
  /** Why the core refused. */
  errorText: (err: unknown) => string;
  onClose: () => void;
}) {
  const t = useT();
  const c = t.connectors;
  const p = usePluginStrings();
  const s = p.connector;
  const [tab, setTab] = useState<"catalog" | "custom">("catalog");
  const [form, setForm] = useState(initial ?? EMPTY_FORM);
  const [advanced, setAdvanced] = useState(needsClient || form.oauthClientId !== "" || form.scopes !== "");
  const [errors, setErrors] = useState<Invalid[]>([]);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [saving, setSaving] = useState(false);
  const adding = initial === null;
  const written = JSON.stringify(toDraft(form)) !== JSON.stringify(toDraft(initial ?? EMPTY_FORM));

  const save = async (next: ConnectorForm, force: boolean): Promise<void> => {
    const problems = checkForm(next, others);
    setErrors(problems);
    setFailure(null);
    // What is wrong shows next to the fields.
    if (problems.length > 0) return setTab("custom");
    setSaving(true);
    try {
      const outcome = await onSave(next, force);
      if (outcome.result === "saved") {
        const waits = next.auth === "automatic" && outcome.test.state === "needs_authorization";
        return onSaved(outcome.id, waits);
      }
      if (outcome.result === "invalid") setErrors(outcome.errors);
      else setFailure({ kind: "test", test: outcome.test });
    } catch (error) {
      setFailure({ kind: "refused", error });
    }
    setTab("custom");
    setSaving(false);
  };

  const pick = (entry: CatalogEntry): void => {
    const next = catalogForm(entry);
    setForm(next);
    setErrors([]);
    setFailure(null);
    if (entry.setup === "automatic") return void save(next, false);
    setAdvanced(true);
    setTab("custom");
  };

  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    void save(form, false);
  };

  const remark = (url: string): string | null => {
    const plugin = usedBy(url);
    return plugin === null ? null : s.repeated(plugin);
  };

  const failed = (() => {
    if (!failure) return needsClient && form === initial ? c.authorize.noRegistration : null;
    if (failure.kind === "refused") return errorText(failure.error);
    return testFailureText(t, failure.test);
  })();

  const custom = (
    <form className="connector-form" onSubmit={onSubmit} noValidate>
      <Editable disabled={saving}>
        <ConnectorFields
          form={form}
          initial={initial ?? EMPTY_FORM}
          errors={errors}
          advanced={advanced}
          onAdvanced={setAdvanced}
          urlNote={remark(form.url)}
          onChange={(patch) => {
            setForm((prev) => ({ ...prev, ...patch }));
            setFailure(null);
          }}
        />
      </Editable>
      {saving && (
        <p className="skills-notice" role="status">
          {c.dialog.testing}
        </p>
      )}
      {failed && (
        <p className="inline-error" role="alert">
          {failed}
        </p>
      )}
      <div className="modal-actions">
        <button type="button" className="btn btn-ghost" onClick={onClose} disabled={saving}>
          {p.form.cancel}
        </button>
        {failure?.kind === "test" && (
          <button type="button" className="btn btn-secondary" onClick={() => void save(form, true)}>
            {adding ? s.addAnyway : s.saveAnyway}
          </button>
        )}
        <button type="submit" className="btn btn-primary" disabled={saving}>
          {adding ? s.submit : s.save}
        </button>
      </div>
    </form>
  );

  return (
    <Dialog title={adding ? s.addTitle : s.editTitle} busy={saving} written={written} onClose={onClose}>
      {adding ? (
        <Tabs
          label={s.addTitle}
          tabs={[
            { key: "catalog", text: s.catalog },
            { key: "custom", text: s.custom },
          ]}
          active={tab}
          disabled={saving}
          onPick={setTab}
        >
          {tab === "custom" ? (
            custom
          ) : (
            <ServiceList labels={t.connectors.catalog} note={(entry) => remark(entry.url)}>
              {(entry) => (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  aria-label={s.addOne(entry.name)}
                  disabled={saving}
                  onClick={() => pick(entry)}
                >
                  {saving && form.url === entry.url ? s.adding : s.submit}
                </button>
              )}
            </ServiceList>
          )}
        </Tabs>
      ) : (
        custom
      )}
    </Dialog>
  );
}
