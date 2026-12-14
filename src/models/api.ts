// The chat-model commands. The backend owns the allowlist and the catalog;
// the renderer only reads them.

import { invoke } from "@tauri-apps/api/core";
import type { ModelInfo } from "./types";

/**
 * The allowlisted chat models the active profile's server serves, headliner
 * first. It also loads each model's data from the server into the catalog.
 */
export function listModels(): Promise<string[]> {
  return invoke<string[]>("models_list");
}

/** Every allowlisted chat model with its data: the server's once `listModels` has run. */
export function loadModelCatalog(): Promise<ModelInfo[]> {
  return invoke<ModelInfo[]>("models_catalog");
}
