// The plugins that come with the app, ready to install: today, one for each
// service of the catalog.

import { catalogForm, type CatalogEntry, type CatalogKey } from "../connectors/catalog";
import { toDraft, type ConnectorForm, type Invalid, type TestResult } from "../connectors/types";
import { commitDraft, discardDraft, openDraft, savePluginConnector } from "./api";
import type { ReviewedSkill } from "./review";
import type { PluginView } from "./types";

export interface AvailablePlugin {
  key: CatalogKey;
  name: string;
  publisher: string;
  connectors: readonly CatalogEntry[];
  skills: readonly ReviewedSkill[];
}

export function availableFrom(entry: CatalogEntry): AvailablePlugin {
  const { key, name, publisher } = entry;
  return { key, name, publisher, connectors: [entry], skills: [] };
}

/** The forms of its connectors, to fill in what they need. */
export function formsOf(plugin: AvailablePlugin): ConnectorForm[] {
  return plugin.connectors.map(catalogForm);
}

export type Installation =
  /** `authorize` is the connector that waits for the user's permission. */
  | { result: "installed"; plugin: PluginView; authorize: string | null }
  | { result: "invalid"; form: number; errors: Invalid[] }
  | { result: "not_connected"; test: TestResult };

/** Create a plugin with the connectors `forms`, in the whole app or in
 *  `project`. If one of them does not connect, nothing is installed. */
export async function install(
  { name, description, project }: { name: string; description: string; project: string | null },
  forms: readonly ConnectorForm[],
): Promise<Installation> {
  const { id, base: empty } = await openDraft();
  const giveUp = async <T>(outcome: T): Promise<T> => {
    await discardDraft(id).catch(() => undefined);
    return outcome;
  };
  try {
    let base = empty;
    let authorize: string | null = null;
    for (const [index, form] of forms.entries()) {
      const saved = await savePluginConnector({
        owner: { scope: "draft", id },
        base,
        draft: toDraft(form),
        force: false,
      });
      if (saved.result === "invalid") return giveUp({ result: "invalid", form: index, errors: saved.errors });
      if (saved.result === "not_saved") return giveUp({ result: "not_connected", test: saved.test });
      base = saved.plugin.base;
      if (saved.test.state === "needs_authorization") authorize ??= saved.id;
    }
    const plugin = await commitDraft({ id, name, description, project });
    return { result: "installed", plugin, authorize };
  } catch (error) {
    throw await giveUp(error);
  }
}
