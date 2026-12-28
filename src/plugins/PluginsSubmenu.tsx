// The "Plugins" entry of the composer's "+" menu: those of the chat's
// project and those of the whole app, each with its switch, then "Create
// plugin" and "Manage plugins". One that has to be approved has "Review"
// instead of the switch.

import { useState } from "react";
import { Submenu, SubmenuAction, SubmenuLink, SubmenuNote, SubmenuSeparator, SubmenuSwitch } from "../composer/Submenu";
import { ConnectorMark } from "../connectors/ConnectorMark";
import { useT } from "../i18n";
import { IconGear, IconPlug, IconPlus } from "../icons";
import { setSkillConnected } from "../skills/api";
import { isTeamConnected } from "../skills/connected";
import { TEAM_PREFIX, usableTeamSkills, type CacheView } from "../skills/team";
import { setPluginEnabled } from "./api";
import { TOOL_WARNING_LIMIT } from "./chat";
import { pluginErrorText } from "./errors";
import type { PluginRoute } from "./PluginScreen";
import { statusText } from "./StatusText";
import { usePluginStrings } from "./strings";
import { sourceOf } from "./teamAdapter";
import { useTeamWork, workOn } from "./teamWork";
import { keyOf, ownerOf, statusOf, type Owner, type PluginView } from "./types";
import type { InChat } from "./useChatPlugins";

export interface PluginsMenu {
  plugins: InChat;
  /** The project to create a plugin in, or `null` for the whole app. */
  createIn: string | null;
  /** Open the Plugins screen, or one inside it. */
  onOpen: (route: PluginRoute | null) => void;
  /** The team's library as the chat sees it. */
  team: CacheView;
  /** The switch of one of the team changed. `id` is what a chat picks it by. */
  onTeamEnabled: (id: string, enabled: boolean) => void;
}

export function PluginsSubmenu({ disabled, ...menu }: PluginsMenu & { disabled: boolean }) {
  const p = usePluginStrings();
  return (
    <Submenu icon={<IconPlug size={18} />} label={p.title} disabled={disabled}>
      {(focusFirst) => <PluginList focusFirst={focusFirst} {...menu} />}
    </Submenu>
  );
}

function PluginList({
  plugins,
  createIn,
  team,
  onTeamEnabled,
  onOpen,
  focusFirst,
}: PluginsMenu & { focusFirst: boolean }) {
  const t = useT();
  const p = usePluginStrings();
  const m = p.menu;
  const { project, app, taken, projectTitle, state, tools, refresh } = plugins;
  const [busy, setBusy] = useState<string | null>(null);
  const { working } = useTeamWork();
  const [failure, setFailure] = useState<{ error: unknown; scope: Owner["scope"] } | null>(null);
  const [first] = [...project, ...app];
  const ofTeam = usableTeamSkills(team)
    .map(({ id, title }) => ({ id, title, teamId: id.slice(TEAM_PREFIX.length) }))
    // The core uses the copy of the user instead of the one they shared.
    .filter(({ teamId }) => !sourceOf(team, teamId, app));
  const empty = !first && ofTeam.length === 0;

  const toggle = async (plugin: PluginView): Promise<void> => {
    const owner = ownerOf(plugin);
    setBusy(keyOf(owner));
    setFailure(null);
    try {
      await setPluginEnabled(owner, !plugin.enabled);
    } catch (error) {
      setFailure({ error, scope: owner.scope });
    }
    await refresh();
    setBusy(null);
  };

  const toggleTeam = async (id: string, enabled: boolean): Promise<void> => {
    await workOn(id.slice(TEAM_PREFIX.length), async () => {
      setFailure(null);
      try {
        await setSkillConnected(id, enabled);
        onTeamEnabled(id, enabled);
      } catch (error) {
        setFailure({ error, scope: "app" });
      }
    });
  };

  const detail = (plugin: PluginView): string | null => {
    if (plugin.scope === "app" && taken.has(plugin.folder)) return m.taken(projectTitle ?? "");
    const status = statusOf(plugin);
    return status?.kind === "authorize" || status?.kind === "failed" ? statusText(p, status) : null;
  };

  const row = (plugin: PluginView) => {
    const [connector] = plugin.connectors;
    const icon = connector ? <ConnectorMark name={connector.name} url={connector.url} /> : <IconPlug size={18} />;
    const key = keyOf(ownerOf(plugin));
    const autoFocus = focusFirst && plugin === first;
    if (plugin.scope === "project" && plugin.approval !== "approved") {
      const { project: id, dir } = plugin;
      return (
        <SubmenuLink
          key={key}
          icon={icon}
          label={plugin.name}
          detail={p.status.review}
          aside={p.review.action}
          name={p.review.actionOne(plugin.name)}
          autoFocus={autoFocus}
          onClick={() => onOpen({ kind: "review", project: id, dir })}
        />
      );
    }
    return (
      <SubmenuSwitch
        key={key}
        icon={icon}
        label={plugin.name}
        detail={detail(plugin)}
        on={plugin.enabled}
        busy={busy === key}
        autoFocus={autoFocus}
        onClick={() => void toggle(plugin)}
      />
    );
  };

  const group = (title: string, rows: readonly PluginView[]) =>
    rows.length > 0 && (
      <div role="group" aria-label={title} className="submenu-group">
        <p aria-hidden="true">{title}</p>
        {rows.map(row)}
      </div>
    );

  return (
    <>
      {state === "loading" && <SubmenuNote>{p.loading}</SubmenuNote>}
      {state === "failed" && <SubmenuNote>{p.loadFailed}</SubmenuNote>}
      {state === "ready" && empty && <SubmenuNote>{p.empty}</SubmenuNote>}
      {failure && <SubmenuNote warning>{pluginErrorText(t, p, failure.error, failure.scope)}</SubmenuNote>}
      {group(m.project, project)}
      {group(m.app, app)}
      {ofTeam.length > 0 && (
        <div role="group" aria-label={p.team.title} className="submenu-group">
          <p aria-hidden="true">{p.team.title}</p>
          {ofTeam.map(({ id, title, teamId }, index) => {
            const on = isTeamConnected(team, teamId);
            return (
              <SubmenuSwitch
                key={id}
                icon={<IconPlug size={18} />}
                label={title}
                detail={null}
                on={on}
                busy={working.has(teamId)}
                autoFocus={focusFirst && !first && index === 0}
                onClick={() => void toggleTeam(id, !on)}
              />
            );
          })}
        </div>
      )}
      {tools > TOOL_WARNING_LIMIT && (
        <SubmenuNote warning>{t.connectors.toolWarning(tools, TOOL_WARNING_LIMIT)}</SubmenuNote>
      )}
      <SubmenuSeparator />
      <SubmenuAction
        icon={<IconPlus size={18} />}
        label={p.create}
        autoFocus={focusFirst && empty}
        onClick={() => onOpen({ kind: "create", project: createIn })}
      />
      <SubmenuAction icon={<IconGear size={18} />} label={m.manage} onClick={() => onOpen(null)} />
    </>
  );
}
