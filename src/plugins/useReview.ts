// The plugin being reviewed. It is read once, so that it never changes
// under the reader, and again only if the core says that it did change.

import { useCallback, useEffect, useRef, useState } from "react";
import { approvePlugin, reviewPlugin } from "./api";
import { isStale } from "./errors";
import { readable, type Review } from "./review";
import type { PluginView } from "./types";

export interface Reviewing {
  review: Review | null;
  /** Why it could not be read or approved. */
  error: unknown;
  busy: boolean;
  /** Approve what is on screen. Resolves to null when it is refused
   *  or the screen already shows another thing. */
  approve: () => Promise<PluginView | null>;
}

const read = (project: string, dir: string): Promise<Review> => reviewPlugin(project, dir).then(readable);

export function useReview(project: string, dir: string): Reviewing {
  const [review, setReview] = useState<Review | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  /** Changes when the screen passes to another plugin or closes. */
  const current = useRef(0);

  useEffect(() => {
    const mine = ++current.current;
    const open = (): boolean => current.current === mine;
    setReview(null);
    setError(null);
    setBusy(false);
    read(project, dir).then(
      (found) => open() && setReview(found),
      (err: unknown) => open() && setError(err),
    );
    return () => {
      current.current++;
    };
  }, [project, dir]);

  const approve = useCallback(async (): Promise<PluginView | null> => {
    if (!review) return null;
    const mine = current.current;
    const open = (): boolean => current.current === mine;
    setBusy(true);
    setError(null);
    try {
      const approved = await approvePlugin(project, dir, review.sha256);
      return open() ? approved : null;
    } catch (err) {
      const again = isStale(err) && open() ? await read(project, dir).catch(() => null) : review;
      if (open()) {
        setReview(again);
        setError(err);
      }
      return null;
    } finally {
      if (open()) setBusy(false);
    }
  }, [project, dir, review]);

  return { review, error, busy, approve };
}
