// The "Connected" switch on a skill card: on, the assistant sees the skill
// in its catalog and can load it by itself; off, the skill is only used
// when the user picks it in the chat. The core stores the choice. While the
// core answers, the switch stays focusable, says it is busy and ignores
// clicks.

import { useId } from "react";
import { useT } from "../i18n";
import { useConnectedToggle } from "./useConnectedToggle";

export type ConnectedSwitchProps = {
  /** The core's id: a local skill id, or `team:<id>` for a team skill. */
  id: string;
  title: string;
  connected: boolean;
  onChanged?: (connected: boolean) => void;
  persist?: (id: string, connected: boolean) => Promise<void>;
};

export function ConnectedSwitch({ id, title, connected, onChanged, persist }: ConnectedSwitchProps) {
  const s = useT().skills;
  const { busy, failed, toggle } = useConnectedToggle(id, onChanged, persist);
  const hintId = useId();

  const state = connected ? s.connected : s.disconnected;
  return (
    <div className="skill-connected">
      <label className="switch-row">
        <span className="switch">
          <input
            type="checkbox"
            role="switch"
            aria-label={s.connectedLabel(title)}
            aria-checked={connected}
            aria-describedby={connected ? undefined : hintId}
            aria-busy={busy}
            checked={connected}
            onChange={(e) => void toggle(e.currentTarget.checked)}
          />
          <span className="switch-track" aria-hidden="true" />
        </span>
        <span className="switch-label">{state}</span>
      </label>
      {!connected && (
        <p className="skill-share-note" id={hintId}>
          {s.connectedHint}
        </p>
      )}
      {failed && (
        <p className="skill-share-note" role="alert">
          {s.connectedError}
        </p>
      )}
    </div>
  );
}
