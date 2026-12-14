// The two-step Delete of a list: the first press arms the row's button,
// the second press on the same row confirms. One row is armed at a time.

import { useCallback, useState } from "react";

export type ArmedDelete = {
  /** Whether the row `id` is armed. */
  isArmed: (id: string) => boolean;
  /** Arm the row `id` and return false, or, when it is already armed,
   *  disarm it and return true: the delete goes ahead. */
  confirm: (id: string) => boolean;
  /** Disarm whatever row is armed. */
  disarm: () => void;
};

export function useArmedDelete(): ArmedDelete {
  const [armedId, setArmedId] = useState<string | null>(null);
  const isArmed = useCallback((id: string) => armedId === id, [armedId]);
  const confirm = useCallback(
    (id: string) => {
      if (armedId !== id) {
        setArmedId(id);
        return false;
      }
      setArmedId(null);
      return true;
    },
    [armedId],
  );
  const disarm = useCallback(() => setArmedId(null), []);
  return { isArmed, confirm, disarm };
}
