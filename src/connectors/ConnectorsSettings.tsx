// Settings → Connectors: the default mode for new connectors, the warning
// when too many tools are on, "Add connector", the "My connectors" cards and
// the catalog of known services not added yet.

import { useState } from "react";
import { ModeSwitch } from "../components/ModeSwitch";
import { useT } from "../i18n";
import { IconArrowLeft, IconPlus } from "../icons";
import { AddConnectorDialog, savedNotice } from "./AddConnectorDialog";
import { CatalogList } from "./CatalogList";
import { catalogForm, notAdded } from "./catalog";
import { ConnectorCard } from "./ConnectorCard";
import { EMPTY_FORM, formFor, overToolLimit, type ConnectorForm, type TestResult } from "./types";
import { useConnectors } from "./useConnectors";
import "./connectors.css";

export function ConnectorsSettings({ onBack }: { onBack: () => void }) {
  const t = useT();
  const c = t.connectors;
  const { snapshot, failed, change, save } = useConnectors();
  const [form, setForm] = useState<ConnectorForm | null>(null);
  const [notice, setNotice] = useState("");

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
          <CatalogList entries={notAdded(snapshot.connectors)} onPick={(entry) => setForm(catalogForm(entry))} />
        )}
      </div>
      {form && (
        <AddConnectorDialog
          key={form.id ?? "new"}
          initial={form}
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
