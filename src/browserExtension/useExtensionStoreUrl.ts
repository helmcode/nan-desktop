// The extension's Chrome Web Store page, asked once from the core.

import { useEffect, useState } from "react";
import { getExtensionStoreUrl } from "./api";

/// null until the core answers (or when it cannot).
export function useExtensionStoreUrl(): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    getExtensionStoreUrl()
      .then((value) => {
        if (alive) setUrl(value);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);
  return url;
}
