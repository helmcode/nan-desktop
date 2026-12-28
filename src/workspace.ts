// Workspace state shared by the composer chip, the user menu and Settings.
//
// The Rust core owns every decision: folders are only added through the
// native picker it opens, whole-computer access only after the user
// confirms the core's native warning. When the assistant asks before acting
// depends on the global permission level, not on the grant. The renderer
// lists grants and asks for changes.

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { grantErrorKind, isComputerWide, type GrantErrorKind } from "./copy";
import { addGrant } from "./core";
import type { GrantView } from "./types";

export interface Workspace {
  /// Private folders of the active profile (most recent last).
  folders: GrantView[];
  /// The whole-computer grant, when whole-computer access is on.
  computerWide: GrantView | null;
  busy: boolean;
  /// Error kind; localized at render time.
  error: GrantErrorKind;
  clearError: () => void;
  refresh: () => Promise<void>;
  /// Opens the native folder picker; resolves to the added (or already
  /// granted) folder, or null when the picker was cancelled or failed.
  pickFolder: () => Promise<GrantView | null>;
  /// Picks a replacement folder; the old grant is revoked only when a new
  /// one was actually added.
  repickFolder: (grantId: string) => Promise<boolean>;
  /// Asks the core to enable whole-computer access; resolves true when the
  /// user confirmed the native warning.
  enableComputerWide: () => Promise<boolean>;
  /// Back to private folders only.
  disableComputerWide: () => Promise<void>;
  removeGrant: (grantId: string) => Promise<void>;
}

/// Grants of one profile.
export async function loadGrants(profileId: string | null): Promise<GrantView[]> {
  const list = await invoke<GrantView[]>("tools_grant_list");
  return list.filter((g) => g.profile_id === profileId);
}

export function useWorkspace(profileId: string | null, projectScope = ""): Workspace {
  const [grants, setGrants] = useState<GrantView[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<GrantErrorKind>("");

  const refresh = useCallback(async (): Promise<void> => {
    try {
      setGrants(await loadGrants(profileId));
    } catch {
      // Keep the last known list on a transient failure.
    }
  }, [profileId]);

  useEffect(() => {
    void refresh();
  }, [refresh, projectScope]);

  const run = useCallback(
    async <T,>(work: () => Promise<T>, fallback: T): Promise<T> => {
      setBusy(true);
      setError("");
      try {
        const result = await work();
        await refresh();
        return result;
      } catch (err) {
        setError(grantErrorKind(err));
        await refresh();
        return fallback;
      } finally {
        setBusy(false);
      }
    },
    [refresh],
  );

  const pickFolder = useCallback(
    async (): Promise<GrantView | null> => {
      if (!profileId) return null;
      return run(() => addGrant(profileId), null);
    },
    [profileId, run],
  );

  const repickFolder = useCallback(
    async (grantId: string): Promise<boolean> => {
      if (!profileId) return false;
      return run(async () => {
        const grant = await addGrant(profileId);
        if (grant === null) return false;
        if (grant.id !== grantId) await invoke("tools_grant_revoke", { grantId });
        return true;
      }, false);
    },
    [profileId, run],
  );

  const enableComputerWide = useCallback(
    async (): Promise<boolean> => {
      if (!profileId) return false;
      return run(async () => {
        const grant = await invoke<GrantView | null>("tools_grant_computer_wide", { profileId });
        return grant !== null;
      }, false);
    },
    [profileId, run],
  );

  const removeGrant = useCallback(
    async (grantId: string): Promise<void> => {
      await run(async () => {
        await invoke("tools_grant_revoke", { grantId });
      }, undefined);
    },
    [run],
  );

  const computerWide = grants.find(isComputerWide) ?? null;

  const disableComputerWide = useCallback(async (): Promise<void> => {
    if (computerWide) await removeGrant(computerWide.id);
  }, [computerWide, removeGrant]);

  return {
    folders: grants.filter((g) => !isComputerWide(g)),
    computerWide,
    busy,
    error,
    clearError: () => setError(""),
    refresh,
    pickFolder,
    repickFolder,
    enableComputerWide,
    disableComputerWide,
    removeGrant,
  };
}
