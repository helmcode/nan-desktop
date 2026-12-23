// A value read from the core and read again whenever a plugin or a
// connector changes. A read that ends after a newer one is dropped.

import { useCallback, useEffect, useRef, useState } from "react";
import { onConnectorsChanged } from "../connectors/api";
import { onPluginsChanged } from "./api";

export interface Fresh<T> {
  value: T | null;
  /** The last read failed. */
  failed: boolean;
  refresh: () => Promise<void>;
}

/** `read` must keep its identity while it reads the same thing. With null
 *  there is nothing to read yet. */
export function useFresh<T>(read: (() => Promise<T>) | null): Fresh<T> {
  const [value, setValue] = useState<T | null>(null);
  const [failed, setFailed] = useState(false);
  const seq = useRef(0);

  const refresh = useCallback(async (): Promise<void> => {
    if (!read) return;
    const ticket = ++seq.current;
    try {
      const next = await read();
      if (ticket !== seq.current) return;
      setValue(next);
      setFailed(false);
    } catch {
      if (ticket === seq.current) setFailed(true);
    }
  }, [read]);

  useEffect(() => {
    void refresh();
    const stops = [onPluginsChanged, onConnectorsChanged].map((on) => on(() => void refresh()));
    return () => {
      seq.current += 1;
      for (const stop of stops) void stop.then((off) => off());
    };
  }, [refresh]);

  return { value, failed, refresh };
}
