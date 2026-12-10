// Settings > Permissions: the permission level, and what no level changes.

import { useRef, type RefObject } from "react";
import { useT } from "../i18n";
import { LevelOptions } from "./LevelOptions";
import type { PermissionLevelState } from "./usePermissionLevel";
import "./permissions.css";

export function PermissionsSettings({
  permission,
  sectionRef,
}: {
  permission: PermissionLevelState;
  sectionRef?: RefObject<HTMLElement | null>;
}) {
  const t = useT();
  const p = t.settings.permissions;
  const levelsRef = useRef<HTMLDivElement | null>(null);
  // Retry disappears as soon as the reload starts, so focus moves to the
  // level the group would take keyboard focus on.
  const retry = (): void => {
    permission.reload();
    levelsRef.current?.querySelector<HTMLButtonElement>('[role="radio"][tabindex="0"]')?.focus();
  };
  return (
    <section className="settings-section" aria-labelledby="perm-title" ref={sectionRef}>
      <h1 id="perm-title">{p.title}</h1>
      <p className="section-lede">{p.lede}</p>

      <h2 id="perm-level" className="settings-subtitle">
        {p.level}
      </h2>
      {permission.loadFailed && (
        <div className="inline-error perm-load-error" role="alert">
          <span>{t.permissions.loadFailed}</span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={retry}>
            {t.permissions.retry}
          </button>
        </div>
      )}
      <div ref={levelsRef}>
        <LevelOptions
          value={permission.level}
          disabled={permission.busy || permission.level === null}
          busy={permission.level === null && !permission.loadFailed}
          onSelect={(level) => void permission.choose(level)}
          labelledBy="perm-level"
        />
      </div>
      {permission.failed && (
        <p className="inline-error" role="alert">
          {t.permissions.failed}
        </p>
      )}

      <h2 id="perm-fixed" className="settings-subtitle">
        {p.fixedTitle}
      </h2>
      <div className="perm-fixed" role="group" aria-labelledby="perm-fixed">
        <div>
          <h3>{p.alwaysAsked.title}</h3>
          <ul>
            <li>{p.alwaysAsked.signIn}</li>
            <li>{p.alwaysAsked.pay}</li>
            <li>{p.alwaysAsked.localNetwork}</li>
          </ul>
        </div>
        <div>
          <h3>{p.neverDone.title}</h3>
          <ul>
            <li>{p.neverDone.secrets}</li>
            <li>{p.neverDone.appData}</li>
            <li>{p.neverDone.outside}</li>
          </ul>
        </div>
        <div>
          <h3>{p.alwaysRecorded.title}</h3>
          <ul>
            <li>{p.alwaysRecorded.audit}</li>
            <li>{p.alwaysRecorded.content}</li>
          </ul>
        </div>
      </div>
    </section>
  );
}
