// Copies a text to the clipboard and reports it as copied for a moment.

import { useCallback, useEffect, useState } from "react";

const COPIED_MS = 1500;

export function useCopyText(text: string): { copied: boolean; copy: () => Promise<void> } {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return undefined;
    const timer = window.setTimeout(() => setCopied(false), COPIED_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copy = useCallback(async (): Promise<void> => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      // The clipboard refused: nothing is reported as copied.
    }
  }, [text]);

  return { copied, copy };
}
