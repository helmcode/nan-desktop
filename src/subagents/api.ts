// Subagents: the renderer side of the core's child runs
// (src-tauri/src/subagents/). The only file that talks to Tauri for them:
// it listens to the card events and the wake-up turns, and stops one run.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** A child's progress: started, thinking or running a tool. */
export const UPDATE_EVENT = "subagents://update";
/** A child settled (completed, failed, stopped or interrupted). Once per run. */
export const DONE_EVENT = "subagents://done";

/** Every `subagents://update` payload, unvalidated. */
export function onSubagentUpdate(handler: (payload: unknown) => void): Promise<UnlistenFn> {
  return listen<unknown>(UPDATE_EVENT, (event) => handler(event.payload));
}

/** Every `subagents://done` payload, unvalidated. */
export function onSubagentDone(handler: (payload: unknown) => void): Promise<UnlistenFn> {
  return listen<unknown>(DONE_EVENT, (event) => handler(event.payload));
}

/** The core started a wake-up turn: a parent turn with no user message. */
export const TURN_STARTED_EVENT = "subagents://turn-started";

/** Every `subagents://turn-started` payload, unvalidated. */
export function onTurnStarted(handler: (payload: unknown) => void): Promise<UnlistenFn> {
  return listen<unknown>(TURN_STARTED_EVENT, (event) => handler(event.payload));
}

/** Stop one run. Resolves false when it was no longer running. */
export function stopSubagent(runId: number): Promise<boolean> {
  return invoke<boolean>("subagents_stop", { runId });
}
