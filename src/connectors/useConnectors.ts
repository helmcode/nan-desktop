// The Connectors section's state: the core's snapshot, kept fresh by the
// core's change event. Responses that arrive after a newer one are dropped.
// A change the user declined in the core's confirmation is not a failure.

import { useCallback, useEffect, useRef, useState } from "react";
import { changeConnectors, isDeclined, listConnectors, onConnectorsChanged, saveConnector } from "./api";
import type { Change, SaveOutcome, SaveRequest, Snapshot } from "./types";

export interface ConnectorsState {
  snapshot: Snapshot | null;
  /** The last list or change failed. */
  failed: boolean;
  change: (change: Change) => Promise<boolean>;
  save: (request: SaveRequest) => Promise<SaveOutcome>;
}

export function useConnectors(): ConnectorsState {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [failed, setFailed] = useState(false);
  const seq = useRef(0);

  const apply = useCallback(async (load: () => Promise<Snapshot>): Promise<boolean> => {
    const ticket = ++seq.current;
    try {
      const next = await load();
      if (ticket === seq.current) {
        setSnapshot(next);
        setFailed(false);
      }
      return true;
    } catch (error) {
      if (ticket === seq.current && !isDeclined(error)) setFailed(true);
      return false;
    }
  }, []);

  useEffect(() => {
    void apply(listConnectors);
    const unlisten = onConnectorsChanged(() => void apply(listConnectors));
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [apply]);

  const change = useCallback((next: Change) => apply(() => changeConnectors(next)), [apply]);

  const save = useCallback(
    async (request: SaveRequest): Promise<SaveOutcome> => {
      const outcome = await saveConnector(request);
      if (outcome.result === "saved") await apply(listConnectors);
      return outcome;
    },
    [apply],
  );

  return { snapshot, failed, change, save };
}
