// Round 6: "Save" on an image in the chat (now the Save item of the image's
// menu). The user's own action, not the agent's: the core opens the NATIVE
// save dialog and writes the image where the user picked, so no folder
// grant is involved. The renderer only names which chat image to save; a
// cancelled dialog is silent, success and failure are reported through
// `onResult` (the chat's notice).

import { useState } from "react";
import { saveImageAs } from "../core";

export type SaveImageResult = { kind: "saved"; path: string } | { kind: "failed" };

/// The Save-as flow behind the Save item of a chat image's menu: one native
/// dialog at a time (`busy` while it is open).
export function useSaveImage(path: string, onResult: (result: SaveImageResult) => void) {
  const [busy, setBusy] = useState(false);

  const save = async (): Promise<void> => {
    if (busy) return;
    setBusy(true);
    try {
      const saved = await saveImageAs(path);
      if (saved) onResult({ kind: "saved", path: saved });
    } catch {
      onResult({ kind: "failed" });
    } finally {
      setBusy(false);
    }
  };

  return { busy, save };
}
