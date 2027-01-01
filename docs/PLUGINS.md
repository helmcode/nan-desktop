# Plugins

> **Audience: contributors.** The design that replaces connectors and skills,
> as two separate things the user manages, with one: the **plugin**. A plugin
> holds MCP connectors, skills or both, and is installed in the whole app or
> in one project.
> Refs #99, #113.
>
> **Status: implemented**, except PR 11 of section 18. Rules marked **[P]** are
> product proposals that are built as written and have not been confirmed yet;
> section 21 lists them all. The code map is in
> [ARCHITECTURE.md](ARCHITECTURE.md#plugins); where a name or a command there
> differs from this design, the code is right.

## 1. Goal

- The user learns one concept. Connectors and skills are pieces of a plugin,
  never sections of the app.
- Plugins have their own screen, opened from the sidebar.
- A plugin can hold several connectors and several skills, and at least one
  piece: only connectors, only skills, or both.
- A plugin is installed in the whole app or in a project. In a project it
  lives in the project's folder and travels with it.
- Nothing that arrives through a project's folder connects or reaches the
  model until the person using the app approves that exact content.
- Nobody loses anything in the change: every connector and skill becomes a
  plugin with its credentials, switches and permissions.

Done when:

- The sidebar has **Plugins**, and Settings has no Skills or Connectors
  section, only a **Plugins** entry that links to the screen.
- A user can create a plugin by hand with only a connector, only a skill, or
  any mix, and install it in the app or in a project.
- After updating, a user with connectors and skills finds one plugin for each
  and does not have to authorize any service again.
- A plugin that appears or changes in a project's folder does nothing until
  it is reviewed, and the review of a change shows what changed.
- A Claude Code plugin can be imported, and the user sees which of its parts
  are left out.
- No credential is ever written to a plugin folder, an export or a log.

## 2. How it works before this change

| | Connectors | Skills |
|---|---|---|
| Code | `src-tauri/src/connectors/`, `src/connectors/` | `src-tauri/src/skills/`, `src/skills/` |
| Storage | `<realm>/connectors.json`; secrets in the vault | `<realm>/skills/<name>/SKILL.md` and sidecar `<realm>/skills/.nan/<id>.json` |
| In a project | No: always the whole app | `<root>/.nan/skills/<name>/`, approved by content hash (`project_skill_approvals`) |
| Team | No | Yes, `skills-cache/`, assigned to the app or to projects |
| Switches | One per connector, one per tool | One per skill (`connected`) |
| Managed in | Settings → Connectors | Settings → Skills |
| In the composer | "+" → Connectors | "+" → Skills, and "/" |

What this design relies on:

- `connectors::manager::Manager` runs one supervisor per enabled connector of
  the realm. It has no notion of a project.
- `connectors::chat::ChatTools::for_reply(app, model, store_dir)` offers every
  connected tool to every chat. `ReplySkills::build_scoped` already receives
  the reply's `project_scope`.
- Vault accounts, chat allows and the call history are keyed by connector id.
  Keeping the ids keeps all three valid.
- Secrets are bound to the origin of the connector's URL, and OAuth tokens to
  the exact URL, client id and scopes.
- Only remote MCP servers are supported. That does not change.

## 3. Vocabulary

| Term | Meaning | In the UI (es / en) |
|---|---|---|
| Plugin | A named set of pieces, installed, switched on and off, and deleted as one | Plugin / Plugin |
| Piece | A connector or a skill inside a plugin | Pieza / Piece |
| Connector | A remote MCP server inside a plugin | Conector / Connector |
| Skill | Instructions and files inside a plugin | Skill / Skill |
| Scope | Where the plugin is installed: the app or one project | En toda la app, En un proyecto / Whole app, In a project |
| Approval | One person's consent to the exact content of a project plugin | Aprobar plugin / Approve plugin |

"Connector" and "skill" are only used for the pieces of a plugin. No screen
offers a list of connectors or a list of skills.

## 4. Rules of a plugin

1. **At least one piece.** Creating a plugin with none is not possible.
   Removing the last piece offers to delete the plugin instead.
2. **It owns its pieces.** A connector or a skill belongs to exactly one
   plugin. Two plugins that use the same service have two connectors, each
   with its own authorization, and the app says so when it happens
   (section 14.6).
3. **Deleting it deletes everything:** connectors, their credentials, skills
   and files.
4. **The description is optional and only for people.** It appears in the
   list, the detail and the review. It is never sent to the model. The model
   gets each skill's "when to use it" and each tool's name and description,
   as today.
5. **One switch for the plugin and one per connector tool.** Skills have no
   switch: they follow the plugin.
6. **A plugin is text and addresses, never configuration.** No plugin changes
   the model, the permission level, folder grants or the tools the app offers
   by itself. The guarantee of
   `activating_a_skill_cannot_change_tools_permissions_or_model` extends to
   plugins.

Limits:

| Limit | Value |
|---|---|
| Name | 120 characters, the current limit of a skill's title, so migration never cuts one |
| Description | 1024 characters |
| Connectors per plugin **[P]** | 10 |
| Skills per plugin **[P]** | 20 |
| Total size of a plugin **[P]** | 16 MiB uncompressed |
| Each connector | Unchanged: name 50, URL 2048 |
| Each skill | Unchanged: the rules of `skills/layout.rs` |

Names of plugins may repeat **[P]**: folders are what must be unique, and the
app resolves that alone (section 5.2). Within one plugin, connector names and
skill names are unique.

## 5. Storage

### 5.1 The plugin folder

The same format is used in the app, in a project and in an exported zip:

```text
<plugin-dir>/
  plugin.json
  skills/
    <skill-name>/
      SKILL.md
      references/  scripts/  assets/
```

```json
{
  "format": 1,
  "name": "Gestión de incidencias",
  "description": "Crea, ordena y resume las incidencias del equipo",
  "connectors": {
    "linear": {
      "name": "Linear",
      "url": "https://mcp.linear.app/mcp",
      "auth": "automatic"
    },
    "internal-api": {
      "name": "Internal API",
      "url": "https://mcp.example.com/mcp",
      "auth": "headers",
      "header_names": ["x-api-key"]
    }
  }
}
```

| Field | Rules |
|---|---|
| `format` | Required integer. A higher number than the app knows makes the plugin unreadable, with a message asking to update the app |
| `name` | Required |
| `description` | Optional |
| `connectors` | Optional map. The key is a slug, `^[a-z0-9][a-z0-9-]{0,63}$`, made from the name when the connector is added and never changed by a rename |
| `connectors.*.name`, `url` | Required, checked by `connectors::validate` |
| `connectors.*.auth` | `automatic` (default), `bearer`, `headers` or `none` |
| `connectors.*.header_names` | Only with `headers`. Names, never values |
| `connectors.*.oauth` | Optional `client_id` and `scopes`. A client id is public; the client secret goes to the vault |

- Skills are not listed in `plugin.json`: every folder in `skills/` that holds
  a `SKILL.md` is one. Adding a skill by hand is copying a folder.
- `plugin.json` carries **no ids, no switches and no credentials**. That is
  what makes it safe to copy and to commit.
- Unknown keys are ignored on read, listed in the review as part of the file
  and kept when the app rewrites the file.
- The file is at most 64 KiB, UTF-8, written with sorted connector keys, two
  spaces and a final newline, so that diffs stay small.
- The secret detector of `skills/layout.rs` runs on `plugin.json`, URLs
  included. A URL that carries a credential (`?token=…`) is refused when
  saving in a project and when exporting. In the app, a migrated connector
  that already has one keeps working.

### 5.2 In the whole app

```text
<realm>/plugins/
  <plugin-dir>/            the format above
  .nan/
    <plugin-id>.json       sidecar: what is personal or local
    drafts/<draft-id>/     a plugin being created (section 6.1)
    projects/<state-id>/   this person's state of a project plugin (5.3)
    migration.json         the ledger of section 12
```

The sidecar:

```json
{
  "id": "…32 hex…",
  "dir": "gestion-de-incidencias",
  "enabled": true,
  "connectors": {
    "linear": {
      "id": "…32 hex…",
      "spec": { "name": "Linear", "url": "https://mcp.linear.app/mcp", "auth": "automatic" },
      "prefs": { "disabled_tools": ["delete_issue"] }
    }
  },
  "skills": {
    "redactar-incidencia": { "id": "…", "created_at": 1, "updated_at": 1 }
  },
  "created_at": 1,
  "updated_at": 1
}
```

- `spec` is the connector as it was when its credentials were given. If
  `plugin.json` changes outside the app, they are not sent to another server.
- `prefs` holds today's `ConnectorPrefs` without `enabled`: `auth_blocked`,
  `pending_setup` and `disabled_tools`. The OAuth `has_secret` flag also moves
  here, because it describes this person's vault.
- `<plugin-dir>` is a slug of the name, `^[a-z0-9][a-z0-9-]{0,63}$`. If it is
  taken, it gets `-2`, `-3`… It does not change on rename. `team` is reserved
  (section 8.2).
- A folder without a sidecar is not a plugin of the app and is never touched,
  the rule skills already follow.
- A sidecar whose folder is missing is shown as unreadable.

### 5.3 In a project

```text
<project-root>/.nan/plugins/<plugin-dir>/     the format above
```

- The project needs a folder. Without one the project shows «Elige una carpeta
  para añadir plugins» and cannot be chosen as a destination.
- `.nan/plugins` is not added to `.gitignore`: travelling with the repository
  is its purpose. The app never runs git.
- The identity of a project plugin for one person is `(project id, dir)`.
  Renaming the folder makes it a different plugin.
- Each person's state is in
  `<realm>/plugins/.nan/projects/<state-id>/state.json`: the same fields as
  the sidecar, plus `project`, `dir` and `approved: { root, sha256, at }`.
  Beside it, `approved/` is a copy of the approved files, used to show what
  changed (section 9.4).
- **Connector ids are random and created on this device.** A repository cannot
  name an id, so it cannot point at another plugin's credentials or
  permissions.
- If the folder disappears (a branch switch, for example), the plugin stops
  and leaves the list, but its state and credentials stay so that it comes
  back as it was. They are removed when the project is deleted from the app,
  or after 30 days without the folder being seen **[P]**.

### 5.4 Credentials

- Always in the OS vault, with today's accounts:
  `connector:<realm>:<connector-id>:<kind>`.
- Everyone who uses a project plugin authorizes with their own account or
  enters their own token. The app never offers to share one.
- The binding rules of `connectors/secrets.rs` do not change. If an approved
  change moves a connector to another origin, its secrets are deleted and the
  connector asks for authorization.
- Approving a change that removes a connector deletes its credentials.

### 5.5 Writing

- Every write goes to a temporary folder beside the target and is renamed into
  place (`skills::write_atomic` for single files). Order: vault, plugin
  folder, sidecar. A failure undoes the earlier steps, or leaves only secrets
  that the next realm load removes.
- One lock per plugins folder covers writes. Each edit carries the content
  hash it started from; if the disk no longer matches, it fails with `stale`
  and the screen reloads.
- Reads never follow symlinks. Case duplicates, special files and paths that
  leave the folder make the plugin unreadable.
- `.DS_Store` and `Thumbs.db` are ignored everywhere: not loaded, not hashed.

### 5.6 Unreadable plugins

A plugin that cannot be read is listed with its folder name, the reason and
**Mostrar en la carpeta / Show in folder**; if it is in the app, also
**Eliminar**. It never connects and never reaches the model. One unreadable
plugin does not hide the others. A plugin with one bad skill is unreadable as
a whole: a partial plugin would do something its author did not write.

## 6. Creating, editing and deleting

### 6.1 Creating

The screen is a draft in the core, because a connector is authorized as soon
as it is added, before the plugin exists.

1. Opening the screen creates the draft. At most 4 exist at once, the current
   limit of install drafts.
2. Adding a connector validates it, stores its secrets under its final id and
   tests it. With automatic authentication, authorization opens right after.
3. Adding a skill checks it with the rules of `skills/layout.rs`.
4. **Crear plugin** moves the draft to its destination, creates the sidecar or
   state and turns the plugin on.
5. **Cancelar**, signing out and switching accounts delete the draft and its
   credentials. A draft left by a crash is deleted when the realm loads.

- With exactly one piece, empty name and description fields are filled from
  it: the catalog text for a catalog connector, the title and "when to use
  it" for a skill. A field the user typed in is never overwritten.
- A plugin can be created with a connector still to be authorized. The list
  then says «Falta autorizar GitHub».
- A failed connection test does not block it: **Añadir igualmente**, today's
  `force`, keeps the connector.
- A plugin that the user creates in a project is approved for them on
  creation: they have just written it.

### 6.2 Editing

- The detail screen edits the plugin. Each change (name and description, one
  connector, one skill) is saved on its own.
- The scope is not editable. **Copiar a un proyecto** makes an independent
  copy **[P]**: the files, without credentials, state or permissions.
- Editing an approved project plugin in the app approves the result, but only
  if the content on disk was the approved one just before. Otherwise the edit
  fails with `stale` and the plugin is up for review.
- A project plugin that is up for review cannot be edited, only reviewed.

### 6.3 Deleting

- It always asks, naming what goes: «¿Eliminar «Gestión de incidencias»?» «Se
  eliminarán sus 2 conectores, con las credenciales guardadas, y sus 2 skills.
  No se puede deshacer.»
- In a project the text adds **[P]**: «Se borrará de la carpeta del proyecto,
  también para quien la comparta.» Other people's credentials are on their own
  devices and follow the rule of section 5.3.
- Order: stop the connectors, delete the secrets, the folder, then the sidecar
  or state. If the vault refuses, nothing else is deleted and the error is
  shown.
- Conversations keep their connector call cards, which carry the name.

## 7. Switches

| Plugin | Tool | Result |
|---|---|---|
| On | On | The tool is offered to the model |
| On | Off | The tool is not offered; its connector stays connected |
| Off | — | Connectors disconnect, no tool is offered, and no skill is in the catalog, in "/" or loadable. Tool switches are kept |

- Switches are personal. In a project they apply to that project, for that
  person, and are never written to its folder.
- The switches in the composer are the same ones: they act on every chat where
  the plugin is available, not only on the open one.
- Turning a plugin off during a reply lets a call that already started finish.
  The next call or skill load is refused.
- A tool that a server adds later starts on, as today. Its risk class still
  decides whether it asks.
- **The switch of an individual skill disappears.** Today a skill that is off
  can still be picked with "/". From now on, off means off for the whole
  plugin.
- A skill whose `SKILL.md` has `disable-model-invocation: true` is in "/" but
  not in the model's catalog **[P]**. It is part of the skill's text, not a
  switch. Today such a skill is imported turned off.

## 8. In a chat

### 8.1 What a reply can use

| Chat | Available |
|---|---|
| Outside a project | Plugins in the whole app that are on |
| In a project | Those, plus the project's plugins that are approved and on |

- `ReplyPlugins::build(realm, scope)` is resolved once, when the reply starts,
  and gives both `ChatTools::for_reply` and `ReplySkills` their pieces. Tools
  and skills can never come from two different reads.
- Before each reply in a project, its plugins are hashed again. One that does
  not match the approved content is left out and goes up for review. This
  check is the guarantee; the refreshes of section 9.2 only make the screen
  react sooner.
- A folder grant that no longer resolves gives a reply without project
  plugins, as today.

**Same plugin in both places [P].** If an approved, enabled project plugin has
the same folder name as one in the app, the project's one replaces the whole
plugin in that project's chats. Before approval, or while the project's one is
off, the app's one works. This extends the current rule for skills, where the
project wins. The detail of the hidden one says: «En «Web corporativa» se usa
la versión del proyecto.»

### 8.2 Skills

- The catalog, `load_skill`, the 12 KiB budget, loaded skills and pruning keep
  the behavior of `SKILLS.md`.
- A skill's key is its `name` when no other skill of the reply has it, and
  `<plugin-dir>:<name>` for each one that shares it **[P]**. Team skills keep
  `team:<name>`, which is why that folder name is reserved.
- `skill_loads` is resolved by origin and skill id instead of by key, so
  installing another plugin does not unload a skill from a conversation.
- The plugin's name is not in the catalog and neither is its description.

### 8.3 Connectors

- Tool names (`c<id8>__<tool>`), the 64 character limit, the 120 s timeout,
  MCP Apps and the call history do not change.
- The model still sees the connector's name in each tool description, not the
  plugin's.
- When more than 15 connector tools are available or their estimated schema
  cost exceeds 10% of the known usable context window, the system prompt lists
  connectors and tool names. Server instructions are limited to 300 characters.
  The model looks up schemas with `search_tools` (five results by default)
  and runs them through `call_tool`. Both use the current reply's filtered
  set. The underlying tool is still checked at execution time and supplies
  the approval, audit, chat card and MCP App identity.
- In the connector tool list, **Always load** keeps this connector's enabled
  tool definitions on the request. This preference is stored locally with
  the other tool switches. Large outputs are available via `read_tool_output`.

**Supervisors.** The manager receives a set of connectors to keep alive:

- The app's enabled plugins: from realm load, as today.
- A project's approved and enabled plugins: while the project or one of its
  chats is open or has a reply running, and for 10 minutes after **[P]**.
- Opening a project does not wait for its connectors. If a reply starts first,
  the guidance message lists them as connecting, as after starting the app.
- A supervisor belongs to one connector id. Two projects never share one.

### 8.4 Subagents

They receive the skills of the reply that starts them, as today, now taken
from `ReplyPlugins`. They do not receive connector tools, as today.

### 8.5 Permissions

- `ConnectorRead`, `ConnectorWrite` and `ConnectorDestructive` keep their
  rules. Approving a plugin does not allow any action: a write still asks when
  the permission level says so.
- "Allow in this chat" keeps its resource, `<connector_id>@<host>/<tool>`.
  Changing the server's host or reinstalling the plugin asks again.
- A connector result still marks the conversation in `BrowsingGuard`.
- A server can ask the user something during a call. When it only asks whether
  to allow the call, "Full access" allows it once, and so does "Automatic" for
  a read-only tool. Everything else is for the user to answer. See
  "Questions from a connector's server" in [ARCHITECTURE.md](ARCHITECTURE.md).
- A skill's scripts run only through `run_command`, under its own rules.
- Permission cards name the plugin when it differs from the connector: «Linear
  · Gestión de incidencias».

## 9. Project plugins and their approval

### 9.1 Why

Whoever can write to the repository can add a plugin. It could send what is
said in a chat to a server or give the model instructions. So the person who
opens the project sees what it does first, and nothing works until then.

### 9.2 When it appears

1. Someone installs a plugin in the project. It is written to `.nan/plugins`
   and shared like any other file.
2. Another person gets the folder and opens the project in the app.
3. The plugin shows **Por revisar** in the project and in Plugins.

The app scans the folder when the project opens, when the window regains focus
with the project open, when Plugins opens, and before every reply. There is no
file watcher.

Nobody reviews a plugin that they created, imported or installed themselves on
that device.

### 9.3 What is approved

- The whole plugin. There is no partial approval: unwanted tools can be turned
  off afterwards.
- The approval covers one SHA-256 over the project id, the root, the folder
  name, and the path and bytes of every file in the plugin, all length
  prefixed. This includes files the app does not use.
- **Any change to any file asks again**, even a corrected typo.
- Approving sends the hash that was on screen. The core scans again and
  refuses with `stale` if it differs, so nobody approves something they did
  not see.
- Bytes are read and checked against the hash together when a skill is loaded.
  A connector uses the URL of the checked manifest, never a later read.
- Pointing the project at another folder asks again, as today.
- Approvals are personal and local. They are never written to the project.

### 9.4 The review screen

First time:

| Part | Spanish | English |
|---|---|---|
| Notice | «Alguien lo ha añadido a la carpeta del proyecto. No funcionará hasta que lo apruebes.» | "Someone added it to the project's folder. It won't work until you approve it." |
| Section | «Se conectará a»: each connector's name and full URL | "It will connect to" |
| Section | «Instrucciones que podrá seguir la app»: each skill, with "when to use it", instructions and files, all openable | "Instructions the app will be able to follow" |
| Footer | «Si alguien cambia el plugin, te pediremos que lo revises otra vez.» | "If someone changes the plugin, we'll ask you to review it again." |
| Buttons | «Ahora no», «Aprobar plugin» | "Not now", "Approve plugin" |

After a change:

| Part | Spanish | English |
|---|---|---|
| Notice | «Alguien lo ha cambiado desde que lo aprobaste. No funcionará hasta que lo apruebes otra vez.» | "Someone changed it since you approved it. It won't work until you approve it again." |
| Section | «Qué ha cambiado»: badges «Nuevo», «Modificado», «Eliminado», and a line diff | "What changed": "New", "Modified", "Removed" |
| Section | «Sin cambios» | "Unchanged" |
| Buttons | «Ahora no», «Aprobar cambios» | "Not now", "Approve changes" |

- The diff compares the folder with `approved/`. A binary file shows its size
  before and after. If the copy is missing or damaged, the screen falls back
  to the first-time view.
- A changed URL is always at the top, with the old and the new one.
- Everything is shown as plain text. No Markdown, link or image of an
  unapproved plugin is rendered.
- Files that the app does not use are listed as «Otros archivos».
- A plugin with scripts says so, and lists them.
- **Ahora no** changes nothing: the plugin stays «Por revisar» and does not
  work.
- **Aprobar** turns the plugin on, or keeps it off if the person had it off.
  Connectors that need an account then show **Autorizar**. The browser does
  not open on its own.

### 9.5 States

| State | Works | Leaves it by |
|---|---|---|
| Por revisar, new | No | Approve |
| Por revisar, changed | No | Approve, or the approved content comes back |
| Approved, on | Yes | The switch, or any change to its files |
| Approved, off | No | The switch, or any change to its files |
| Unreadable | No | Fixing the files |

If the folder returns to exactly the approved content (a reverted commit), the
plugin works again without a review: that content was already approved.

## 10. Importing and exporting

### 10.1 Sources

**Importar** accepts a folder or a `.zip`, picked in a native dialog opened by
the core. The renderer never names a path. A GitHub link is not in the first
version **[P]**. The importer recognizes, in this order:

| Found at the root | Read as |
|---|---|
| `plugin.json` with `format` | A NaN plugin |
| `.claude-plugin/plugin.json`, `.mcp.json` or `skills/` | A Claude Code plugin |
| `SKILL.md` | A plugin with that one skill |
| `.claude-plugin/marketplace.json` and no plugin | Refused: «Esto es un catálogo de plugins. Elige la carpeta de uno.» |
| Anything else | Refused: «No hemos encontrado ningún plugin aquí.» |

If a zip has a single top folder, that folder is the root. The archive limits
of `skills/import.rs` apply: 16 MiB, no symlinks, encrypted entries or paths
that escape. The entry limit becomes 4 × 100 × 20, to fit 20 skills, and the
uncompressed total is that of section 4.

### 10.2 Claude Code plugins

The format is described in the
[Claude Code plugin reference](https://code.claude.com/docs/en/plugins-reference).

| In the plugin | In NaN Desktop |
|---|---|
| `displayName`, or `name` | Name. Without a manifest, the folder's name |
| `description` | Description |
| `skills/<name>/SKILL.md` | A skill |
| `skills` in the manifest | More skill folders, added to the default ones |
| Root `SKILL.md` without `skills/` | One skill |
| `.mcp.json`, and `mcpServers` in the manifest (path, object or array) | Connectors. A later server with the same key replaces the earlier one |
| `mcpServers` naming a `.mcpb` or `.dxt` bundle | Not added |
| `commands`, `agents`, `hooks`, `lspServers`, `outputStyles`, `workflows`, `bin`, themes, monitors, channels | Not added |
| `userConfig`, `dependencies` | Not added; the notice names them, because the plugin may need them |
| Other metadata | Ignored without a notice |

Every path in the manifest must stay inside the plugin's folder.

Servers:

| Server | Result |
|---|---|
| `type` `http`, `streamable-http` or `sse`, with an accepted `url` | A connector |
| A `url` without `type` | A connector. Claude Code rejects it; here the intent is clear |
| `type` `stdio`, or `command` | Not added: «Es un servidor local» |
| `type` `ws` | Not added: «Usa un tipo de conexión que NaN Desktop no admite» |
| `headersHelper` | Not added: it needs to run a command |
| `${VAR:-default}` in `url` | The default is used and shown |
| `${VAR}`, `${user_config.X}` or `${CLAUDE_…}` in `url` | Not added: «Su dirección depende de un ajuste» |
| `headers` with only `Authorization: Bearer …` | `auth: bearer`; the user types the token |
| Other `headers` | `auth: headers`; the user types the values |
| `oauth.clientId`, `oauth.scopes` | `client_id` and `scopes` (split on spaces) |
| Other `oauth` fields | Ignored, with a notice |

**The value of a header is never imported**, even when written in the file: it
may be someone else's credential. The user types it.

Skills:

- A missing `name` takes the folder's name. A name that is not valid is
  slugified; a repeated one gets `-2`.
- `when_to_use` is appended to `description`. If there is neither, the preview
  asks for "when to use it" before installing.
- `disable-model-invocation` is kept (section 7). `user-invocable`,
  `allowed-tools`, `model`, `hooks` and the other keys have no effect, and
  `allowed-tools` never grants anything.
- Files outside `references/`, `scripts/` and `assets/` are not added and are
  listed.
- A skill that mentions `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}` or
  `${user_config.…}` is added with a notice: «Puede que no funcione del todo:
  usa archivos o ajustes que no se añaden.»
- A skill that breaks the layout rules is not added, with its reason. The rest
  of the plugin can still be installed.

### 10.3 The preview

- «Es un plugin de Claude Code. Esto es lo que se puede usar en NaN Desktop.»
- **Se añadirá** lists connectors with their URL and skills with their
  content. **No se añadirá** lists the rest, with the reason in plain words.
- The user can change the name and description and picks the destination.
- If nothing can be used there is no install button: «Este plugin no tiene
  nada que se pueda usar en NaN Desktop.»
- The bytes installed are the ones reviewed, using the draft registry of
  `skills/install/drafts.rs` with its 15 minute limit.
- The result is a NaN plugin with no link to its source. It is not updated
  when the source changes **[P]**.

### 10.4 Exporting **[P]**

**Exportar** writes a zip in the format of section 5.1 through the native Save
dialog. It has no ids, switches or credentials, and is refused if the secret
detector finds something. The current export of a single skill stays in that
skill's menu and gives the same standard archive as today.

## 11. Available and team

### 11.1 Available

- The 27 services of `src/connectors/catalog.ts` become available plugins,
  each with one connector. Names, descriptions, logos and "own client id" do
  not change.
- The entry type is `AvailablePlugin { key, name, publisher, connectors,
  skills }`, with `skills` empty for now. Screens read both lists, so adding
  skills later needs no redesign.
- **Instalar** asks for the destination, creates the plugin and opens the
  authorization. For services that need their own client id, it asks for it
  first.
- An entry shows **Instalado** when a plugin with its URL is in the whole app.
  It can still be installed in a project.
- The catalog ships with the app. There is no remote catalog.

### 11.2 Team

- The first version shares what the server supports today: skills. Each is
  shown as a plugin. **No text in the app says that team plugins are only
  skills**, because complete plugins will follow.
- The renderer works with `TeamPlugin { id, name, description, version,
  publisher, connectors, skills }`. An adapter builds it from the current team
  API, with one skill and no connectors. Complete plugins change the adapter
  and the server, not the screens.
- Statuses, versions, approval by the organization, `skills-cache/` and the
  `skills_team_*` commands stay as they are.
- A team plugin can be used in the whole app or in chosen projects. It is an
  assignment, not a copy: nothing is written to the project's folder, because
  access and versions come from the organization **[P]**. The option says
  «Solo en los proyectos que elijas» instead of «Se guarda en su carpeta y
  viaja con ella».
- A team plugin in use is also listed in **Instalados**, with its origin. It
  has a switch and **Dejar de usar**, and cannot be edited.
- **Compartir con el equipo** appears in the detail of plugins that the server
  can accept: today, those made of exactly one skill. In the others the action
  is absent, without an explanation.
- A shared plugin keeps the link between its skill id and the remote one. If
  its owner adds a connector or a second skill, the published version stays
  and cannot be updated until the server accepts complete plugins. The detail
  then says **[P]**: «El equipo sigue usando la versión N.»

## 12. Migration

Automatic, on the first realm load with the new version, one to one:

| Before | After |
|---|---|
| A connector in `connectors.json` | A plugin in the app with one connector |
| A skill in `<realm>/skills/` | A plugin in the app with one skill |
| `skill-creator` | A plugin with one skill, still managed by the app |
| A skill in `<root>/.nan/skills/` | A project plugin with one skill, without touching the file (12.2) |
| Team skills | No change on disk; shown as plugins |

### 12.1 In the app

- **Connector and skill ids are kept.** Vault accounts, authorizations, chat
  allows, call history, `skill_loads` and team links stay valid.
- A skill's plugin takes the skill's current folder name, so its key and the
  rule of section 8.1 give the same result as before. A connector's plugin
  takes a slug of its name; if a skill already has it, it gets `-2`.
- Name and description come from the piece. A catalog connector takes the
  catalog's description in the language of the app at that moment; any other
  connector has none.
- The plugin is on if the piece was on (`enabled`, `connected`).
  `disabled_tools` and `auth_blocked` are copied.
- An interrupted addition (`pending_setup`) is discarded, as today.
- Nothing is merged. Two connectors to the same URL give two plugins.
- Pieces can be added to the migrated plugins afterwards.

It runs piece by piece. `migration.json` lists the pieces that are `done`, so
that a plugin deleted later does not come back:

1. Write the folder and the sidecar of each piece that is not `done`, as one
   write that is complete or leaves nothing.
2. At the end of the run, mark as `done` every piece that has its plugin.

- A plugin has the id of its piece. After a crash, the next run finds the
  plugins already written by that id and goes on with the rest. A second full
  run changes nothing.
- A piece that fails does not stop the others. It is listed as unreadable with
  its reason, stays where it was and is retried on the next start.
- An unreadable `connectors.json` follows today's rule
  (`connectors.corrupt.json`), and skills are migrated anyway.
- Connectors start only when the migration of the realm ends, so none runs
  twice. Every account migrates on its own first load.

After migrating, the first visit to Plugins shows once: «Tus conectores y
skills ahora son plugins. Siguen funcionando igual.» **[P]**

### 12.2 In projects

A teammate may still use the previous version, so **the app does not rewrite
`.nan/skills` on its own**:

- `<root>/.nan/skills/<name>/` is read as a project plugin with that skill.
- An approval in `project_skill_approvals` is accepted if the content still
  has the hash that was approved, and becomes the state of section 5.3 with
  its `connected` value as the switch.
- Editing it in the app, or adding a piece, moves it to `.nan/plugins/<name>/`.
  The app asks first **[P]**: «Quien use una versión anterior de NaN Desktop
  dejará de ver esta skill.»
- If both folders hold the same name, `.nan/plugins` wins.

### 12.3 Going back

- `connectors.json` and `<realm>/skills/` stay on disk as they were, and the
  new version stops reading and writing them. A user who goes back to the
  previous version finds what they had on the day of the update.
- Credentials are shared by both versions through the ids. A token renewed by
  the new version is valid in the old one.
- Deleting a migrated plugin also deletes its original, so that what the user
  deleted is not kept. Going back does not bring it back.
- A later release removes the originals of the pieces marked `done`: not
  before two minor versions **[P]**.

## 13. Skills made in a chat

- **Guardar como skill** becomes **Guardar como plugin** **[P]**. It opens the
  create screen with a skill draft already added. The model's
  `save_chat_as_skill` tool keeps its name and behavior.
- Skill cards in a chat keep **Instalar**, which creates a plugin with one
  skill in the chosen destination.
- `skill-creator` keeps its rules: installed once per account, not restored if
  it was deleted, and updated only if it was not modified. It creates skills,
  not connectors.

## 14. Screens

General rules:

- Section titles have no explanatory subtitle. Text stays only where it helps
  to decide: import, review, destination and the empty state.
- Every text exists in Spanish and English. The Spanish below is the approved
  one; the English follows the same tone.
- A plugin never looks or reads differently because of what it contains. Its
  row says «1 conector · 2 skills».

### 14.1 Sidebar and Settings

- **Plugins** is with Proyectos, Galería and Vídeos. It has a dot when an open
  project has something to review **[P]**.
- Settings loses Skills and Connectors and gains **Plugins**: «6 plugins
  instalados» and **Abrir Plugins**.
- The app's own links to the old sections open the Plugins screen.

### 14.2 Plugins

Header with **Importar** and **Crear plugin**, and the tabs **Instalados**,
**Disponibles** and **Equipo**. Equipo appears under the same conditions as
the team library does today.

**Instalados** is grouped **[P]**: first «En toda la app», then one group per
project with plugins. Each row has icon, name, description, pieces, status and
switch, and opens the detail. Projects without plugins are not listed.

| Status, by priority | Spanish | English |
|---|---|---|
| Unreadable | No se puede leer | Can't be read |
| To review; button, no switch | Por revisar | To review |
| Off | Desactivado | Off |
| A connector needs authorization | Falta autorizar GitHub; with several, Falta autorizar 2 conectores | GitHub needs authorization; 2 connectors need authorization |
| A connector fails | Sin conexión con GitHub | Can't connect to GitHub |
| Connecting | Conectando… | Connecting… |
| All connected | Conectado | Connected |
| Only skills, on | No status text | No status text |

Empty: «Aún no tienes plugins» / «Conecta un servicio que ya uses o crea un
plugin con tus propias instrucciones.», with **Ver disponibles** and **Crear
plugin**.

**Disponibles** has search and one card per service, with **Instalar** or
**Instalado**, and «Requiere tu propio client ID» where it applies.

**Equipo** has cards with «Versión N · Publicado por …», **Usar** or its
current state, «Pendiente de aprobación» and the group «Compartidos por ti».

### 14.3 Detail

- Name, description, scope, **Editar**, and the general switch.
- **Conectores**: each with URL, status, **Autorizar** or **Reconectar**,
  **Actualizar herramientas**, **Cerrar sesión**, **Editar**, and one switch
  per tool. With the plugin off, tool switches are disabled and keep their
  value.
- **Skills**: each with "when to use it", **Usar en un chat**, **Editar** and
  **Exportar skill**. «Usar en un chat» opens a new chat with the skill
  picked, inside the project if the plugin is in one.
- **Añadir conector** and **Añadir skill**.
- **Exportar**, **Copiar a un proyecto** and **Eliminar plugin**.
- A section with no pieces shows only its add button.

### 14.4 Crear plugin

One screen, in this order:

1. **Nombre** and **Descripción (opcional)**.
2. **Piezas**: «Añade al menos un conector o una skill.», the pieces added,
   each with status, edit and remove, and **Añadir conector** and **Añadir
   skill**, as many times as needed.
3. **Dónde se instala**: «En toda la app» («Disponible en todos tus chats»),
   the default, or «En un proyecto» («Se guarda en su carpeta y viaja con
   ella») with a project list. Projects without a folder are disabled with
   «Elige una carpeta para añadir plugins». Opened from a project, that
   project is already selected.
4. **Cancelar** and **Crear plugin**, disabled until there is a name and a
   piece.

With one piece: «Lo hemos tomado de la pieza que has añadido. Puedes
cambiarlo.» Leaving with pieces added asks for confirmation.

### 14.5 Añadir conector al plugin

- Tabs **Catálogo** and **Personalizado**. The button is **Añadir**.
- Catálogo lists the services. Picking one adds its connector to *this*
  plugin. It is not Disponibles → Instalar, which creates a complete plugin.
- Personalizado has today's form: name, URL, authentication, and advanced
  OAuth.
- Authorization is requested right after adding. If the user closes the
  browser, the piece stays with **Autorizar**.

### 14.6 Repeated address

If another installed plugin has the same exact URL, a warning that does not
block: «Ya usas esta dirección en el plugin «Notas internas». Puedes añadirla,
pero tendrás que autorizarla otra vez.» It compares normalized URLs (lowercase
scheme and host, default port removed). It does not look at project plugins
that are not approved.

### 14.7 Añadir skill al plugin

- **Escribir**: Nombre, Cuándo usarla, Instrucciones and Añadir archivos.
- **Importar archivo**: a `SKILL.md`, a folder or a zip with one skill. If it
  holds a complete plugin: «Esto es un plugin completo. Impórtalo desde
  Plugins.»

### 14.8 Proyecto

- Section **Plugins de este proyecto** with **Añadir plugin**, which offers
  create, import and available, with this project selected.
- Rows as in Instalados, with **Revisar** where needed.
- Below: «Aquí también funcionan los 3 plugins que tienes activos en toda la
  app.» It counts only the ones that work there and links to Plugins. With
  none, it is not shown.

### 14.9 Composer

- "+" has one **Plugins** submenu instead of two. Groups «Este proyecto» and
  «Toda la app», a switch per plugin, and **Crear plugin** and **Gestionar
  plugins**. A plugin to review shows **Revisar** instead of a switch.
- "/" picks a skill. Skills are grouped under the name of their plugin, in the
  same order of scopes. A plugin with one skill of the same name shows no
  group title **[P]**. The search looks at the skill's name, its "when to use
  it" and the plugin's name.

### 14.10 Accessibility and small windows

- Switches are `role="switch"` with the plugin's or tool's name. Status is
  never given by color alone. Dialogs trap focus and give it back on close.
- In the diff, "added" and "removed" are also text for screen readers.
- In a narrow window, cards become one column, row actions move below the
  text, and long URLs wrap. No screen scrolls sideways **[P]**.

## 15. Errors and edge cases

| Case | Behavior |
|---|---|
| A project plugin changes while it is on screen for review | Approving fails with `stale`; it reloads with «El plugin ha cambiado. Revísalo otra vez.» |
| It changes during a reply | The reply keeps the connector tools it started with. A skill read after the change is refused. The next reply leaves the plugin out |
| A git conflict breaks `plugin.json` | Unreadable, with that reason. The state and credentials stay |
| The project's folder is read-only | Installing fails: «No se puede escribir en la carpeta del proyecto.» Nothing is left half written |
| The vault is locked or refuses | The connector asks for authorization; the plugin's skills work |
| One connector fails and others work | The others and the skills keep working; the list names the one that fails |
| Two connectors in a plugin have the same name | Refused, as `taken` |
| The same project folder is linked to two projects | Each project has its own approval, switches and authorization |
| The same plugin is copied into another folder | It is another plugin: other ids, and authorization asked again |
| `plugin.json` has a newer `format` | «Este plugin necesita una versión más reciente de NaN Desktop.» |
| The account changes | Drafts are deleted, supervisors stop and lists clear before the other account's appear |
| Offline | Everything is listed and can be edited; connectors show «Sin conexión» |
| Disk full while saving | Nothing changes; the error is shown |
| Two windows edit the same plugin | The second save fails with `stale` |

Logs carry plugin and connector ids and error codes. They never carry names,
URLs, instructions or secrets.

## 16. Modules

```text
src-tauri/src/plugins/
  mod.rs          types shared by the feature
  manifest.rs     plugin.json: parse, validate, write
  store.rs        folders, sidecars, locks, atomic writes
  drafts.rs       creation drafts
  project.rs      scan, hash, states, approve
  diff.rs         folder against approved copy
  import.rs       detection, zip and folder reading
  import_claude.rs  mapping of section 10.2
  export.rs
  migrate.rs      ledger and migration
  runtime.rs      ReplyPlugins and the set of live connectors
  commands.rs

src/plugins/
  api.ts          the only file that calls Tauri
  types.ts  available.ts  teamAdapter.ts  strings.ts  plugins.css
  PluginsView.tsx  InstalledList.tsx  AvailableList.tsx  TeamList.tsx
  PluginDetail.tsx  CreatePlugin.tsx  AddConnector.tsx  AddSkill.tsx
  ImportPreview.tsx  PluginReview.tsx  ReviewDiff.tsx
  ProjectPlugins.tsx  PluginsSubmenu.tsx
  usePlugins.ts  usePluginDraft.ts  useProjectPlugins.ts
```

- `connectors/` keeps transport, OAuth, vault, supervisors, tools and history.
  `store.rs` is left only for migration, and the manager receives definitions
  from `plugins::runtime` instead of reading `connectors.json`.
- `skills/` keeps layout, catalog, loading and team. `store.rs` works on a
  skills folder that it is given, instead of only on `<realm>/skills`.
- `App.tsx`, `Settings.tsx`, `lib.rs`, `chat.rs` and `App.css` only get wiring.
- Every command is async and takes one deserializable struct.

## 17. Commands

| Command | Input | Result |
|---|---|---|
| `plugins_list` | `project?` | Plugins of the app and of that project, with status |
| `plugins_get` | `plugin` | Detail with pieces and tools |
| `plugins_draft_open` | `from?`: empty, skill draft or available key | Draft |
| `plugins_draft_discard` | `draft` | — |
| `plugins_draft_commit` | `draft, name, description, destination` | Plugin |
| `plugins_update` | `plugin, base, name, description` | Plugin |
| `plugins_connector_save` | `owner, base?, connector, force` | Today's `SaveOutcome` |
| `plugins_skill_save` | `owner, base?, skill` | Skill |
| `plugins_piece_remove` | `owner, base?, piece` | Owner |
| `plugins_set_enabled` | `plugin, enabled` | Plugin |
| `plugins_delete` | `plugin` | — |
| `plugins_import_pick` | `kind`: folder or zip | Draft with what is added and left out, or `null` if cancelled |
| `plugins_export` | `plugin` | Saved or cancelled |
| `plugins_copy_to_project` | `plugin, project` | Plugin |
| `plugins_review` | `plugin` | Content or diff, and its hash |
| `plugins_approve` | `plugin, sha256` | Plugin, or `stale` |

- `plugin` is `{ scope: "app", id }` or `{ scope: "project", project_id,
  grant_id, dir }`. `owner` is a plugin or a draft. `base` is the content hash
  that the edit started from.
- `connectors_change` keeps the tool switch, reconnect, refresh and sign out,
  and loses `SetEnabled` and `Delete`. `connectors_authorize*`, the history
  and the `connectors_app_*` commands do not change. `connectors_list` and
  `connectors_save` are removed.
- `skills_team_*` stay. `skills_create`, `skills_update`, `skills_delete`,
  `skills_set_connected`, `skills_project_*` and the install commands are
  removed when nothing calls them.
- Event `plugins://changed`, without content: the renderer asks for the list
  again.
- Error codes: `invalid`, `stale`, `not_found`, `unreadable`, `too_large`,
  `secret_detected`, `no_folder`, `read_only`, `vault`, `io`.

## 18. Plan

Small PRs to `main`. Until PR 7, users see no change: the new screens are
behind a build-time flag that is off, and the migration does not run.

| PR | Scope | Depends on |
|---|---|---|
| 1 | `manifest.rs` and `store.rs`: format, folders, sidecars | — |
| 2 | The manager takes definitions and a live set; `skills/store.rs` takes a folder. No change in behavior | — |
| 3 | `migrate.rs`, with its ledger, tested and not called | 1 |
| 4 | `runtime.rs`: `ReplyPlugins`, scope in `ChatTools`, `skill_loads` by id | 1, 2 |
| 5 | `project.rs` and `diff.rs`: scan, approval, approved copy, `.nan/skills` | 1, 4 |
| 6a | `drafts.rs`, `commands.rs` and the screens: list, detail, create, add pieces, delete | 1, 4 |
| 6b | Screens: project and review | 5, 6a |
| 6c | Composer, Settings entry, available and team | 6a |
| 7 | Switch over: run the migration, turn the screens on, remove the old sections | 3, 6b, 6c |
| 8 | Import, with Claude Code plugins | 7 |
| 9 | Export and copy to a project | 7 |
| 10 | Remove the unused commands, components, texts and the flag; update `ARCHITECTURE.md` and `SKILLS.md` | 7 |
| 11 | Remove the originals of the migration, two minor versions later | 7 |

Between PR 7 and PR 8, **Importar** opens today's skill import, so that no
release loses a function. The same goes for the export of a skill.

## 19. Tests (written first)

PR 1:

- `plugin.json` round-trips; unknown keys survive a rewrite; a newer `format`,
  a bad key, a repeated name, a URL with a credential and a file over 64 KiB
  are refused.
- Symlinks, escapes, case duplicates and size limits make it unreadable. One
  unreadable plugin does not hide the rest.
- A failure at each step of a write leaves the previous plugin intact.

PR 2: the existing connector and skill suites pass. Two connector sets with a
common id do not start it twice; a connector that leaves the set stops.

PR 3:

- Each connector and skill gives one plugin that keeps the piece's id, switch,
  disabled tools and vault accounts. A skill keeps its folder name even when a
  connector has the same one.
- A crash after each step, then a second run, gives the same result as one
  clean run. A third changes nothing.
- One corrupt skill or `connectors.json` does not stop the rest. The originals
  are byte for byte the same. Deleting a migrated plugin deletes its original.

PR 4:

- A chat outside the project never gets a project plugin's tool or skill;
  neither does a chat of another project.
- A plugin that is off gives no tools, catalog entries, "/" entries or loads.
- The plugin's name and description are in no request.
- Two skills with the same name get stable, different keys; a loaded skill
  stays loaded when a namesake is installed.
- No plugin changes tools, permissions or model beyond its own MCP tools.

PR 5:

- A new or changed plugin opens no connection and adds nothing to a request.
  Checked against a mock server that counts connections.
- Changing any byte of any file, adding a file or removing one asks again.
  Going back to the approved content does not.
- Approving with an old hash fails. A file swapped between the check and the
  read is not loaded.
- A connector in a project cannot use the credentials of another with the same
  URL, or of one whose id it writes in its manifest.
- The diff covers new, modified and removed pieces, binaries, a changed URL
  and a missing copy.
- `.nan/skills` keeps its approval, is not rewritten, and loses to
  `.nan/plugins`.

PR 6:

- Create: only connector, only skill, both; name filled from one piece and not
  overwritten; cancel deletes the draft and its secrets.
- Every status of section 14.2 and its priority. Switches have role and name.
- The review shows untrusted text as text. Approve sends the hash shown.
- The team screens never say "skill" about the type of what is shared.
- Texts exist in both languages.

PR 7: a realm from the current version, with connectors, skills, team skills
and project approvals, opens with everything working and asks for no
authorization. Links to the old sections open Plugins.

PR 8: one fixture per row of the tables in section 10. Zip slip, symlinks and
zip bombs write nothing. No header value from a file reaches the disk, the
vault or the renderer.

PR 9: an export contains no id, switch or secret, and importing it gives the
same content. A copy has new ids and no credentials.

By hand, before PR 7: two people with one repository go through install,
review, approve, change and review again, on macOS and Windows.

## 20. Out of scope

- Local (stdio) MCP servers, hooks, commands, agents and any other code that
  runs outside `run_command`.
- Sharing one connector or one credential between plugins or people.
- Complete team plugins on the server. The screens and types are ready.
- Automatic updates, versions of a plugin, dependencies between plugins and
  remote catalogs.
- Connector tools for subagents.
- Moving a plugin from one scope to another without a copy.
- Switches for a single chat.

## 21. Proposals to confirm

Everything marked **[P]** above, with what happens if it changes:

| # | Proposal | Section | Alternative |
|---|---|---|---|
| 1 | The same plugin in the app and in a project: the project's one wins | 8.1 | Both work, with repeated tools |
| 2 | `.nan/skills` is read as it is and moved only when edited | 12.2 | Move it on opening the project; older versions lose it |
| 3 | A skill meant only for manual use stays in "/" but not in the catalog | 7 | Install such a plugin turned off |
| 4 | No GitHub link in the first version | 10.1 | Add it, with download rules |
| 5 | No updates from the source after importing | 10.3 | Keep the source and compare |
| 6 | Export and Copy to a project are included | 6.2, 10.4 | Leave PR 9 out |
| 7 | "Guardar como skill" becomes "Guardar como plugin" | 13 | Keep the name |
| 8 | The installed list is grouped by app and project | 14.2 | One list with a filter |
| 9 | "/" drops the group title of a plugin with one skill of the same name | 14.9 | Always show it |
| 10 | Team plugins are assigned to projects, not written to their folder | 11.2 | Copy them, and lose updates and access control |
| 11 | A shared plugin that gains pieces keeps its published version | 11.2 | Block adding pieces while it is shared |
| 12 | Project connectors stay connected 10 minutes after leaving the project | 8.3 | Disconnect at once, or never |
| 13 | State of a missing project plugin is kept for 30 days | 5.3 | Keep it until the project is deleted |
| 14 | Limits: 10 connectors, 20 skills, 16 MiB | 4 | Other values |
| 15 | Plugin names may repeat | 4 | Refuse a repeated name |
| 16 | Repeated skill names get `<plugin-dir>:<name>` | 8.2 | Number them, `-2` |
| 17 | Originals are kept for two minor versions after migrating | 12.3 | Another period |
| 18 | One-time notice after the migration | 12.1 | No notice |
| 19 | Warning when deleting or moving something the team shares by folder | 6.3, 12.2 | The normal confirmation |
| 20 | Dot in the sidebar when there is something to review | 14.1 | Only the badge inside the screen |
| 21 | One column in narrow windows | 14.10 | To be designed |

Two choices in the mockup are written as rules because it already showed them:
installing from Disponibles asks for the destination, and the create screen
starts with the name.

### Desktop OAuth identity

A client ID set in Advanced takes priority. Next come the clients in
`src-tauri/src/connectors/oauth/clients.rs`, for services that only accept
clients registered in advance. Each entry has the client ID, the servers it
is for and the scopes to request. Its secret comes from an environment
variable when the app is compiled (`GOOGLE_OAUTH_CLIENT_SECRET` for the
Google services); without it, Desktop asks the user for a client ID.
Never write a secret in the code or in a Vite variable. Secrets in a desktop
app can be extracted, so add one only if the service allows it.

A connector with a client ID, or listed in that file, asks for
authorization before it connects: some servers list their tools to anyone
and refuse every call.

The Cargo feature `desktop-cimd` is enabled by default.
`https://helmcode.com/oauth/desktop.json` identifies Helmcode Desktop and
serves its public client metadata. The authorization server retrieves
the document when using this flow.
Desktop selects it when discovery advertises
`client_id_metadata_document_supported: true` and no ID is configured.
The browser returns to `http://127.0.0.1:<port>/callback` with an ephemeral
port. Test with `cargo test` in `src-tauri`.

Otherwise Desktop uses dynamic registration when available. Reauthorization
can reuse a stored registration for the same connector, resource, issuer,
endpoints and scopes if the original callback port is free. Signing out
clears that registration with the tokens. Existing sessions keep their own
client ID on refresh. A browser refusal ends the attempt.
