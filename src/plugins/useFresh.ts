// A value read from the core and read again whenever a plugin or a
// connector changes, and when the user comes back to the window: the files
// of a project may have changed meanwhile. A read that ends after a newer
// one is dropped.

import { useCallback, useEffect, useRef, useState } from "react";
import { onConnectorsChanged } from "../connectors/api";
import { onPluginsChanged } from "./api";

export interface Fresh<T> {
  value: T | null;
  /** The last read failed. */
  failed: boolean;
  /** Why, or null. */
  error: unknown;
  refresh: () => Promise<void>;
}

/** `read` must keep its identity while it reads the same thing. With null
 *  there is nothing to read yet. */
export function useFresh<T>(read: (() => Promise<T>) | null): Fresh<T> {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState<unknown>(null);
  const seq = useRef(0);

  const refresh = useCallback(async (): Promise<void> => {
    if (!read) return;
    const ticket = ++seq.current;
    try {
      const next = await read();
      if (ticket !== seq.current) return;
      setValue(next);
      setError(null);
    } catch (err) {
      if (ticket === seq.current) setError(err ?? new Error());
    }
  }, [read]);

  useEffect(() => {
    if (!read) return;
    const again = (): void => void refresh();
    again();
    window.addEventListener("focus", again);
    const stops = [onPluginsChanged, onConnectorsChanged].map((on) => on(again));
    return () => {
      seq.current += 1;
      window.removeEventListener("focus", again);
      for (const stop of stops) void stop.then((off) => off());
    };
  }, [read, refresh]);

  return { value, failed: error !== null, error, refresh };
}
