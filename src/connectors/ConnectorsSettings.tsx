// Settings → Connectors: the default mode for new connectors, the warning
// when too many tools are on, "Add connector", the "My connectors" cards and
// the catalog of known services not added yet.

import { useState } from "react";
import { ModeSwitch } from "../components/ModeSwitch";
import { useT } from "../i18n";
import { IconArrowLeft, IconPlus } from "../icons";
import { AddConnectorDialog, savedNotice } from "./AddConnectorDialog";
import { CatalogList } from "./CatalogList";
import { catalogForm, notAdded, type CatalogEntry } from "./catalog";
import { ConnectorCard } from "./ConnectorCard";
import { EMPTY_FORM, formFor, overToolLimit, toDraft, type ConnectorForm, type TestResult } from "./types";
import { useConnectors } from "./useConnectors";
import "./connectors.css";

export function ConnectorsSettings({ onBack }: { onBack: () => void }) {
  const t = useT();
  const c = t.connectors;
  const { snapshot, failed, change, save } = useConnectors();
  const [form, setFormState] = useState<ConnectorForm | null>(null);
  // Whether the open dialog authorizes its saved connector straight away.
  const [authorizeNow, setAuthorizeNow] = useState(false);
  // The catalog entry being saved before its dialog opens.
  const [connecting, setConnecting] = useState<string | null>(null);
  const [notice, setNotice] = useState("");

  const setForm = (next: ConnectorForm | null, authorize = false): void => {
    setAuthorizeNow(authorize);
    setFormState(next);
  };

  // A catalog service is saved as it is and goes straight to the browser;
  // the form opens only when it does not connect that way.
  const connectFromCatalog = async (entry: CatalogEntry): Promise<void> => {
    const draft = catalogForm(entry);
    setConnecting(entry.key);
    setNotice("");
    try {
      const outcome = await save({ draft: toDraft(draft), force: false });
      if (outcome.result === "saved" && outcome.test.state === "needs_authorization") {
        setForm({ ...draft, id: outcome.id }, true);
      } else if (outcome.result === "saved") setNotice(savedNotice(c, entry.name, outcome.test));
      else setForm(draft);
    } catch {
      setForm(draft);
    } finally {
      setConnecting(null);
    }
  };

  const mine = snapshot?.connectors.filter((connector) => connector.origin === "mine") ?? [];
  const otherNames = (snapshot?.connectors ?? [])
    .filter((connector) => connector.id !== form?.id)
    .map((connector) => connector.name);

  const onSaved = (name: string, test: TestResult): void => {
    setForm(null);
    setNotice(savedNotice(c, name, test));
  };

  return (
    <section className="settings connectors-view" aria-labelledby="connectors-title">
      <header className="settings-header">
        <button type="button" className="btn btn-ghost btn-sm" onClick={onBack}>
          <IconArrowLeft size={16} />
          {c.back}
        </button>
        <h1 id="connectors-title">{c.title}</h1>
        <p className="section-lede">{c.lede}</p>
      </header>
      <div className="settings-body">
        <div className="connectors-toolbar">
          <button type="button" className="btn btn-primary" onClick={() => setForm(EMPTY_FORM)}>
            <IconPlus size={16} />
            {c.add}
          </button>
          {snapshot && (
            <ModeSwitch
              label={c.defaultMode}
              showLabel
              value={snapshot.default_mode}
              onChange={(mode) => void change({ kind: "set_default_mode", mode })}
            />
          )}
        </div>
        {failed && (
          <p className="inline-error" role="alert">
            {snapshot ? c.actionFailed : c.loadFailed}
          </p>
        )}
        {notice && (
          <p className="skills-notice" role="status">
            {notice}
          </p>
        )}
        {snapshot && overToolLimit(snapshot) && (
          <p className="connectors-warning" role="note">
            {c.toolWarning(snapshot.enabled_tools, snapshot.tool_warning_limit)}
          </p>
        )}
        <h2 className="settings-subtitle">{c.mine}</h2>
        {snapshot && mine.length === 0 ? (
          <p className="grant-empty">{c.empty}</p>
        ) : (
          <ul className="connector-list">
            {mine.map((connector) => (
              <ConnectorCard
                key={connector.id}
                connector={connector}
                onChange={(next) => void change(next)}
                onEdit={(target) => setForm(formFor(target))}
              />
            ))}
          </ul>
        )}
        {snapshot && (
          <CatalogList
            entries={notAdded(snapshot.connectors)}
            connecting={connecting}
            onPick={(entry) => void connectFromCatalog(entry)}
          />
        )}
      </div>
      {form && (
        <AddConnectorDialog
          key={form.id ?? "new"}
          initial={form}
          authorizeFirst={authorizeNow}
          startAuthorizing={authorizeNow}
          otherNames={otherNames}
          onSave={save}
          onSaved={onSaved}
          onAuthorized={(name) => {
            setForm(null);
            setNotice(c.authorize.done(name));
          }}
          onClose={() => setForm(null)}
        />
      )}
    </section>
  );
}
