// Making a plugin of the user from one of the team.

import { fileToBase64 } from "../chat/attachments";
import type { TeamSkill } from "../skills/team";
import { commitDraft, discardDraft, openDraft, savePluginSkill } from "./api";
import type { PluginView } from "./types";

/** Create a plugin of the app with the content of `skill`. */
export async function copyToApp(skill: TeamSkill): Promise<PluginView> {
  const { title, description, instructions, references } = skill;
  const added = await Promise.all(
    references.map(async ({ name, content }) => ({ name, data: await fileToBase64(new File([content], name)) })),
  );
  const draft = await openDraft();
  try {
    await savePluginSkill({
      owner: { scope: "draft", id: draft.id },
      base: null,
      skill: { kind: "form", name: null, title, description, instructions, added, removed: [] },
    });
    return await commitDraft({ id: draft.id, name: title, description, project: null });
  } catch (error) {
    // Its files are also cleared the next time the app starts.
    await discardDraft(draft.id).catch(() => undefined);
    throw error;
  }
}
