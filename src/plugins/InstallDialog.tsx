// Install an available plugin: where, and first the client ID of the
// services that need the user's own.

import { useState, type FormEvent } from "react";
import { ConnectorFields } from "../connectors/ConnectorFields";
import { checkForm, type ConnectorForm, type Invalid, type TestResult } from "../connectors/types";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { formsOf, install, type AvailablePlugin } from "./available";
import { Destination, type Target } from "./Destination";
import { Dialog } from "./Dialog";
import { Editable } from "./Editable";
import { pluginErrorText, testFailureText } from "./errors";
import { usePluginStrings } from "./strings";
import type { PluginView } from "./types";

type Failure =
  | { kind: "invalid"; form: number; errors: Invalid[] }
  | { kind: "test"; test: TestResult }
  | { kind: "refused"; error: unknown };

export function InstallDialog({
  plugin,
  initial,
  project,
  projects,
  onInstalled,
  onClose,
}: {
  plugin: AvailablePlugin;
  /** The destination that is picked at first. */
  initial: Target;
  project: string | null;
  projects: readonly Project[];
  /** `authorize` is the connector that waits for the user's permission. */
  onInstalled: (plugin: PluginView, authorize: string | null) => void;
  onClose: () => void;
}) {
  const t = useT();
  const c = t.connectors;
  const p = usePluginStrings();
  const [choice, setTarget] = useState(initial);
  const target: Target = project === null ? choice : { kind: "project", project };
  const [untouched] = useState(() => formsOf(plugin));
  const [forms, setForms] = useState(untouched);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [saving, setSaving] = useState(false);

  const asksClient = (index: number): boolean => plugin.connectors[index].setup === "own_client";
  const incomplete = forms.some(
    (form, index) => asksClient(index) && form.auth === "automatic" && form.oauthClientId.trim() === "",
  );

  const change = (index: number, patch: Partial<ConnectorForm>): void => {
    setForms((prev) => prev.map((form, i) => (i === index ? { ...form, ...patch } : form)));
    setFailure(null);
  };

  const run = async (): Promise<void> => {
    const problems = forms.map((form) => checkForm(form, []));
    const wrong = problems.findIndex((errors) => errors.length > 0);
    if (wrong >= 0) return setFailure({ kind: "invalid", form: wrong, errors: problems[wrong] });
    setFailure(null);
    setSaving(true);
    const project = target.kind === "app" ? null : target.project;
    try {
      const done = await install({ name: plugin.name, description: c.catalog.about[plugin.key], project }, forms);
      if (done.result === "installed") return onInstalled(done.plugin, done.authorize);
      setFailure(done.result === "invalid" ? { kind: "invalid", ...done } : { kind: "test", test: done.test });
    } catch (error) {
      setFailure({ kind: "refused", error });
    }
    setSaving(false);
  };

  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    void run();
  };

  const failed = (() => {
    if (failure?.kind === "refused") return pluginErrorText(t, p, failure.error, target.kind);
    return failure?.kind === "test" ? testFailureText(t, failure.test) : null;
  })();

  return (
    <Dialog title={p.available.installOne(plugin.name)} busy={saving} written={forms !== untouched} onClose={onClose}>
      <form className="connector-form" onSubmit={onSubmit} noValidate>
        <Editable disabled={saving}>
          {forms.map(
            (form, index) =>
              asksClient(index) && (
                <div key={plugin.connectors[index].key} className="connector-form">
                  <p className="skill-hint">{c.catalog.ownClientHint}</p>
                  <ConnectorFields
                    form={form}
                    initial={untouched[index]}
                    errors={failure?.kind === "invalid" && failure.form === index ? failure.errors : []}
                    advanced
                    onAdvanced={() => undefined}
                    onChange={(patch) => change(index, patch)}
                  />
                </div>
              ),
          )}
          {project === null && <Destination target={target} projects={projects} onChange={setTarget} />}
        </Editable>
        {saving && (
          <p className="skills-notice" role="status">
            {p.available.installing}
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
          <button
            type="submit"
            className="btn btn-primary"
            disabled={saving || incomplete || (target.kind === "project" && target.project === "")}
          >
            {p.available.install}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
