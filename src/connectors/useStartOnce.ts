// Runs `start` once, when the component mounts with `enabled` set.

import { useEffect, useRef } from "react";

export function useStartOnce(enabled: boolean, start: () => void): void {
  const started = useRef(false);
  const latest = useRef(start);
  latest.current = start;
  useEffect(() => {
    if (!enabled || started.current) return;
    started.current = true;
    latest.current();
  }, [enabled]);
}
