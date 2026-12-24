// The changes to the pieces of a plugin, installed or being created. Each
// one is saved on its own and followed by a read, so the next one starts
// from what is on disk.

import { useCallback, useState } from "react";
import { changeConnectors } from "../connectors/api";
import { toDraft, type Change, type ConnectorForm } from "../connectors/types";
import { useAuthorize, type AuthorizeState } from "../connectors/useAuthorize";
import { removePiece, savePluginConnector, savePluginSkill } from "./api";
import { ownerOf, type ConnectorSaved, type Piece, type PluginView, type SkillRequest } from "./types";

export interface Pieces {
  busy: boolean;
  /** Why the last change to a piece was refused. */
  error: unknown;
  /** `base` is the version of the plugin that the user was looking at when
   *  the edit began. Rejects when the core refuses. */
  saveConnector: (base: string | null, form: ConnectorForm, force: boolean) => Promise<ConnectorSaved>;
  /** Resolves to false when the user closed the file dialog. */
  saveSkill: (base: string | null, skill: SkillRequest) => Promise<boolean>;
  remove: (base: string | null, piece: Piece) => Promise<void>;
  change: (change: Change) => Promise<void>;
  /** How the authorization of this connector is going. */
  authorizing: (id: string) => AuthorizeState;
  /** Resolves to true when the server needs an OAuth client ID. */
  authorize: (id: string) => Promise<boolean>;
  cancelAuthorization: () => void;
}

const IDLE: AuthorizeState = { kind: "idle" };

export function usePieces(plugin: PluginView, refresh: () => Promise<void>): Pieces {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [target, setTarget] = useState<string | null>(null);
  const { state, start, cancel } = useAuthorize();
  const owner = ownerOf(plugin);

  const run = async (job: () => Promise<unknown>): Promise<void> => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await job();
    } catch (err) {
      setError(err);
    } finally {
      await refresh();
      setBusy(false);
    }
  };

  const authorize = useCallback(
    async (id: string): Promise<boolean> => {
      setTarget(id);
      return (await start(id)).result === "no_registration";
    },
    [start],
  );

  return {
    busy,
    error,
    saveConnector: async (base, form, force) => {
      try {
        return await savePluginConnector({ owner, base, draft: toDraft(form), force });
      } finally {
        await refresh();
      }
    },
    saveSkill: async (base, skill) => {
      try {
        return (await savePluginSkill({ owner, base, skill })) !== null;
      } finally {
        await refresh();
      }
    },
    remove: (base, piece) =>
      run(async () => {
        if (base !== null) await removePiece({ owner, base, piece });
      }),
    change: (change) => run(() => changeConnectors(change)),
    authorizing: (id) => (id === target ? state : IDLE),
    authorize,
    cancelAuthorization: cancel,
  };
}
