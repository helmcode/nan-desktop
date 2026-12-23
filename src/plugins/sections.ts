import type { SettingsPane } from "../components/UserMenu";

/** Whether Settings lists the section: Plugins takes the place of Skills
 *  and Connectors. */
export function sectionShown(section: SettingsPane, plugins: boolean): boolean {
  if (section === "plugins") return plugins;
  return !plugins || (section !== "skills" && section !== "connectors");
}
