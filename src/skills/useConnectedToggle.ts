// Turns a skill's "Connected" switch on or off through the core. While the
// core answers, `busy` is true and further toggles are ignored; a refusal
// sets `failed` until the next try.

import { useState } from "react";
import { setSkillConnected } from "./api";

export function useConnectedToggle(
  id: string, onChanged?: (connected: boolean) => void, persist = setSkillConnected,
) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  async function toggle(next: boolean): Promise<void> {
    if (busy) return;
    setBusy(true);
    setFailed(false);
    try {
      await persist(id, next);
      onChanged?.(next);
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  return { busy, failed, toggle };
}
