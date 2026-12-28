# Skills

> **Audience: contributors.** The design that makes nan-desktop follow the
> [Agent Skills specification](https://agentskills.io): skills stored as
> standard folders, a catalog of names and descriptions in the context, the
> instructions when a skill is used, and its other files only when the
> model asks for them. Skills are shared with the team as whole folders.
> Refs #113.
>
> **A skill is part of a plugin.** [PLUGINS.md](PLUGINS.md) says where skills
> are stored, how they are created, imported and approved, and which ones a
> chat has. This document is about the skill folder itself, how a skill
> reaches the model, and team skills. Section 2 and the plan of section 4
> describe the starting point and the order of the work.

## 1. Goal

- An active skill costs its instructions and an index of its files on each
  request, never the content of those files.
- The model sees a catalog of the user's skills and loads one when a task
  matches it.
- A skill is a standard folder (`SKILL.md`, `references/`, `scripts/`,
  `assets/`) that can be copied to or from any other Agent Skills client.
- A team skill is shared complete, with its scripts and assets.
- The security posture holds: a skill is text, never configuration. A
  script runs only through `run_command`, under its existing rules, plus
  one stricter rule for scripts written by someone else (section 11).

Done when:

- A skill with large references costs only its instructions and an index
  per request until the model reads a file.
- The picker still turns a skill on, and that skill is always in context.
- No skill, however it is loaded, changes the offered tools, folder
  grants, permission level or model (the existing `chat::tests` guarantee).

## 2. How it works before this change

- A skill is one JSON record, `<realm>/skills/<id>.json`: title,
  description, instructions and up to 5 text references. `SKILL.md` only
  exists when a skill is shared.
- The user turns on one skill per conversation from the picker
  (`src/skills/skills.ts`, `activeSkillFor`). Only its id reaches the core.
- `chat_send` resolves it and `compose_messages` adds one system message:
  `skills::context_block_scoped` = preamble + instructions + **every
  reference inline**, on every request of the conversation.
- The model is never told which skills exist. The `description` is not
  sent at all.
- The team sync downloads every approved bundle in the background.

## 3. The protocol

| Level | What | When it is in the context |
|---|---|---|
| 1. Metadata | `name` + `description` | Always, in a catalog |
| 2. Instructions | the `SKILL.md` body | When the skill is activated |
| 3. Resources | `references/`, `scripts/`, `assets/` | When the model reads or runs one |

What this design takes from the specification and its client guide:

- The catalog lists only `name` and `description`. Skills the model may not
  use are left out of it, not just refused.
- Activation goes through a dedicated tool whose `key` is an enum of the
  catalog, so the model cannot invent one.
- The activation result wraps the body in identifying tags, gives the
  skill's directory so relative paths resolve, and **lists the skill's
  files without reading them**.
- A skill already in the context is not injected again.
- Activated skill content is protected from context pruning (section 9).
- Front matter keys other than `name`, `description` and `metadata` do not
  change behavior. `allowed-tools` never grants anything.

## 4. Plan

Seven small PRs, in this order. PRs 1 to 4 resolve #113 and only touch this
repo. PRs 5 and 6 change the team library server and its admin console, which
are not in this repo. PR 7 depends on them being live.

| PR | Scope | Depends on |
|---|---|---|
| 1 | Refactor: move the skill code into `src-tauri/src/skills/` (section 5) | — |
| 2 | Standard folders: storage, migration, import, scripts and assets (section 6) | 1 |
| 3 | On demand: catalog, `load_skill`, loaded skills, picker, switch (sections 7–10) | 2 |
| 4 | Team: download only on **Use** (section 12) | 3 |
| 5 | Server: accept and serve complete bundles (section 13) | — |
| 6 | Admin console: review every file of a bundle (section 13) | 5 |
| 7 | Share and download complete bundles, other people's scripts and content (sections 11, 13) | 2, 4, 5, 6 |

Each PR writes its tests first (section 14).

## 5. Module layout (PR 1)

Every skill piece of the core lives in one feature folder. **PR 1 only moves
files** (`git mv`, then the `mod`/`use` lines), with no change in behavior,
so the guardrails see renames, not new code.

```text
src-tauri/src/skills/
  mod.rs          ← skills.rs
  team.rs         ← skills_team.rs
  save_tool.rs    ← tools/save_skill.rs
```

Later PRs add:

```text
  store.rs        PR 2: the folder store and the migration
  layout.rs       PR 2: path, extension and size rules (shared by store, import, team)
  import.rs       PR 2: import a folder or a zip
  context.rs      PR 3: the activation block (instructions + index)
  catalog.rs      PR 3: the <available_skills> block, keys and permission
  load_tool.rs    PR 3: the load_skill tool
  session.rs      PR 3: skills loaded in a conversation
  script_guard.rs PR 7: detects commands that use another person's skill folder
```

- `lib.rs` keeps `crate::skills_team` working with
  `use skills::team as skills_team;`.
- The context-block code moves from `mod.rs` to `context.rs` in PR 3,
  because that is the code being rewritten. Its `expect` and
  `allow(dead_code)` go away in the move.
- The renderer side stays in `src/skills/`. New IPC calls go in
  `src/skills/api.ts`.

## 6. Standard folders (PR 2)

### 6.1 On disk

The skill folder is the same inside a plugin. `<realm>/skills/` is where an
account without plugins keeps them: at the first start each one becomes a
plugin with the same id (PLUGINS.md, section 12).

```text
<realm>/skills/
  weekly-report/              the skill, a standard folder
    SKILL.md
    references/template.md
    scripts/build.py
    assets/logo.png
  .nan/<id>.json              app data for the skill (never in the folder)
```

- **`SKILL.md`** front matter: `name` (equal to the folder name),
  `description`, and `metadata.title` for the title the app shows. The body
  is the instructions.
- **`.nan/<id>.json`**: `{ id, dir, connected, created_at,
  updated_at }`. The `id` stays stable across renames, so share links and
  conversations that refer to it keep working. A folder without a sidecar is
  not a skill of the app (folders appear only through the app).
- **Rename.** Changing the title changes `name` and renames the folder; the
  sidecar's `dir` follows.

### 6.2 Layout rules (`layout.rs`)

The same rules apply to local skills, imports, team downloads and shares.
They must match the server's rules exactly (section 13).

- At the root: only `SKILL.md`, `references/`, `scripts/` and `assets/`.
- At most 3 path segments. Each segment matches
  `[A-Za-z0-9][A-Za-z0-9._-]*`: no hidden files, no `..`, no spaces.
- No two paths that differ only in case (macOS and Windows file systems
  ignore case).
- No symlinks, devices or empty directories.
- Extensions by folder:
  - `references/`: `md txt json yaml yml csv`, text.
  - `scripts/`: `py sh bash js mjs cjs ts sql`, text.
  - `assets/`: `md txt json yaml yml csv html css xml`, text, and
    `png jpg jpeg gif webp`, binary.
- Text files: valid UTF-8, no NUL byte, no BOM, and the secret detector
  passes.
- Binary files: their first bytes match the extension (PNG, JPEG, GIF,
  WebP signatures). A file with an executable signature (`MZ`, ELF,
  Mach-O) is refused whatever its name.
- Sizes (to confirm with the server): `SKILL.md` 64 KiB, text file
  256 KiB, binary file 2 MiB, 100 files, 8 MiB per skill.

### 6.3 Writing to disk

- A skill is written to a temporary sibling folder and renamed into place,
  so a crash never leaves half a skill.
- Paths are re-checked under the skill folder before every write. Writes
  never follow a symlink.
- Files are created `0644`: nothing in a skill is directly executable.
- On macOS, files that came from someone else (team downloads, imports)
  carry the `com.apple.quarantine` attribute.

### 6.4 Migration

At startup, each `<realm>/skills/<id>.json` becomes a folder plus its
sidecar:

- The folder name is the record's `name`, with `-2`, `-3`… on a collision.
- References keep their paths under `references/`.
- The JSON file is removed only after the folder is written and passes
  `layout.rs`. Running the migration again changes nothing.
- A record that fails validation stays as it is and is reported once.

### 6.5 Editing and import

The dialogs are those of a plugin (PLUGINS.md, sections 6 and 10). For the
skill inside:

- The form edits the title, description, instructions and the text files.
  The other files are listed with their size and can be added or removed.
- **Importing a folder or a zip** checks, before anything is
  written: the layout rules, a limit on the uncompressed size, and refusal
  of zip entries that leave the destination or are symlinks.
- An imported `SKILL.md` with `disable-model-invocation: true` starts with
  disconnected. That key can only narrow what the model
  sees, never widen it.

## 7. The catalog (PR 3)

A system message after the app's system prompt and before any skill block.

```text
<preamble>

<available_skills>
<skill key="weekly-report" source="local">Writes the weekly report. Use when: weekly report, informe semanal.</skill>
<skill key="team:brand-voice" source="team" author="Ana">…</skill>
</available_skills>
```

- **Preamble.** It says that the descriptions were written by the user or a
  teammate, are data and not instructions, and that the model should call
  `load_skill` with a skill's `key` when a task matches its description.
- **Entries.** The skills of the plugins that the reply can use: those of the
  app that are on, and in a project also its approved ones.
- **Keys.** A local skill uses its `name`. If plugins share a skill `name`,
  each of those skills uses `<plugin folder>:<name>` instead. A team skill uses
  `team:<name>`. Any other key that is taken gets `-2`, `-3`…
  The key resolves to a stored id through the catalog built for this reply.
- **Order.** Sorted by key, so the prefix stays byte-identical between
  requests and the provider's prompt cache keeps working.
- **Budget.** 12 KiB for the whole block. Over budget, descriptions are cut
  evenly (at least 200 characters each); still over, the last entries are
  dropped and one line says how many. Those skills still work from the
  picker.
- **Escaping.** Every value is attribute-escaped or delimiter-neutralized:
  `<available_skills`, `<skill`, `<skill_content`, `<skill_resources` and
  their closing tags, in any case.
- **Empty.** No skills: no catalog message and no `load_skill` tool.
- **Snapshot.** Built once per reply, in `run_turn`.

## 8. The `load_skill` tool (PR 3)

Offered when the catalog has an entry or a skill block has files. An `async`
handler in `skills/load_tool.rs`, dispatched from `chat.rs` like
`save_chat_as_skill`.

```json
{
  "name": "load_skill",
  "parameters": {
    "key":  { "type": "string", "enum": ["<catalog keys>"] },
    "file": { "type": "string", "description": "Optional. A text file from the skill's resource list, e.g. references/template.md" }
  },
  "required": ["key"]
}
```

**Without `file`: activation.** The preamble that matches the skill's
provenance, the instructions, the skill's directory and the index of its
files. **No file is read.** The index lists every file except `SKILL.md`,
with its size, and marks binaries.

```text
<skill_content key="weekly-report" source="local">
<preamble>
## Working order
…
Skill directory: /Users/…/skills/weekly-report
Relative paths in this skill are relative to that directory.
<skill_resources>
<file path="references/template.md" bytes="41200"/>
<file path="scripts/build.py" bytes="3100"/>
<file path="assets/logo.png" bytes="18000" binary="true"/>
</skill_resources>
</skill_content>
```

**With `file`.** That one text file, delimited the same way. The path must
be in the index and passes `layout.rs` again. A binary file is refused:
binaries never reach the model. A file read is not sticky (section 9).

**Errors** are a short tool result, never an error of the turn: unknown
key, not permitted, no longer available, file not in the index, binary file.

- Every load re-reads the skill from the store, so a skill revoked during
  the reply is refused.
- Loading a skill already in the context (forced or recorded) returns
  "already loaded" plus its index, not the instructions again.

## 9. Loaded skills stay loaded (PR 3)

Tool results are replayed only for the last `TRACE_KEEP_TURNS` (2) replies
and within `REPLAY_BUDGET_BYTES` (32 KB), so a skill loaded in turn N would
be gone by turn N+3.

1. `load_skill` without `file` records the skill in `skill_loads`
   (`skills/session.rs`), a table of the chat database whose rows are removed
   with their conversation. A row is identified by the conversation, where the
   skill comes from and its id. It also holds the skill's key, which is updated
   when it changes, for example because another plugin brings a skill with the
   same name.
2. From the next request on, each recorded skill is sent as its own system
   block, built like the forced skill (instructions + directory + index),
   after the catalog, sorted by key.
3. A recorded skill that is no longer available or allowed is dropped from
   the block and from the record. If the place it comes from cannot be read,
   it is only left out of that reply: the record stays.

The cost stays bounded by what the model used: instructions and indexes.

## 10. Which skills the model may load (PR 3)

This is not part of the app's permission level (Ask, Automatic, Full
access; see `SECURITY.md`). The level decides when an *action* asks; this
decides which skill *text* the model may bring into the context. Loading a
skill is never an action that asks, at any level.

- **The user, from the picker:** always loads. Picking is consent.
- **The model, through `load_skill`:** decided by one control.

```text
team skill not adopted with Use          -> not in the app
switch off                               -> disconnected
anything else                            -> connected
```

| Result | In catalog | On `load_skill` |
|---|---|---|
| connected | yes | loads |
| disconnected | no | refused, even if the model guesses the key |

- One function, `skills::catalog::connected`, used by the catalog and the
  tool, in the core.
- Nothing but the switch turns a skill off: not an admin, a teammate or a
  sync.
- It only decides whether text enters the context. It never changes the
  permission level, the offered tools, the grants or the model.

### 10.1 The "Connected" switch

- An installed skill has no switch of its own: its plugin's switch turns off
  everything in it, for the model and for the picker. A team skill adopted
  with Use has its own (`role="switch"`, `aria-checked`), **on by default**.
- It takes effect on the next request.
- Stored in the plugin's sidecar and, for a team skill, in the team cache
  index. Never sent to the server, never part of a bundle or its hash.
- IPC: one `async` command, `skills_set_connected { id, connected }`
  with `team:<id>`, called from `src/skills/api.ts`.

### 10.2 The forced skill (picker)

- The user turns a skill on for the conversation and it is always in the
  context, as instructions + directory + index (`skills/context.rs`).
- Turning it off removes its block, not the skills recorded in section 9.

## 11. Running scripts and other people's skills (PRs 3 and 7)

There is no new tool. A script runs only when the model calls the existing
`run_command`, under the permission level (`SECURITY.md`, decision table):
offered only with a workspace and when not switched off, `cwd` inside a
workspace folder, 120 s, 64 KiB of output. The command runs with the user's
permissions; there is no sandbox.

- `load_skill` gives the skill's directory, so the model runs
  `python <dir>/scripts/build.py`. Files are `0644`, so scripts run through
  their interpreter, never as `./build.sh`.
- The file tools still cannot read or write the app data folder; skill
  files reach the model only through `load_skill`.
- The user's own skills add nothing: their scripts follow the level like
  any other command.

### 11.1 Another person's script (PR 7)

A `run_command` whose command line refers to the folder of a team skill the
user did not write gets its own risk class, `Risk::SkillScript`, in
`permissions/risk.rs`, with its row in `decide.rs` and in the decision table
of `SECURITY.md`:

| Action | Ask | Automatic | Full access |
|---|---|---|---|
| Run another person's skill script | asks | asks | runs |

- **"Allow in this chat"** is offered, keyed by the skill
  (`resource = "skill:<id>"`), not by the folder grant. An allow given for
  ordinary commands in that folder never covers it, and one given for a
  skill covers only that skill in that conversation.
- The card names the skill and its author.
- `skills/script_guard.rs` does the detection, in the core, on the
  canonical cache path, ignoring case on macOS and Windows. The approval
  code asks it before computing the risk of a `run_command`.
- It is a guard, not a sandbox: a command that copies the script elsewhere
  first is not detected. The level and the outside-content guard
  still apply to that command.

### 11.2 Team skill text is trusted by origin

Team skills are published inside the user's organization, so their text is
trusted like a shared repository: loading one with `load_skill` does not
mark the outside-content guard (`permissions/guard.rs`). That guard lasts
one task, while a loaded skill stays in the context for the rest of the
conversation (section 9), so marking only the turn that loaded it would
protect one turn and nothing after.

- The risk grows with scripts (section 11.1): a team script that runs asks
  as described there, whatever the guard says.
- A protection for skill text, if it is needed, is designed with PR 7 and
  must hold for every request the skill stays loaded, restarts included.

## 12. Team skills: download only on Use (PR 4)

- The background sync refreshes the list (titles, descriptions, status)
  and downloads **no bundle on its own**.
- **Use** downloads the bundle into the offline cache, as a folder
  (`skills-cache/<profile>/<id>/<sha>/`), and records the skill as adopted
  for that profile.
- **Stop using** removes the adoption and its cached folder.
- An adopted skill gets the newest served version on the next sync. A skill
  no longer served is purged with its adoption and its switch state.
- Only adopted skills enter the catalog and the picker's team section.
- Updating a shared skill is unchanged: the author edits it and presses
  "Share again". An org share goes back to review while the approved
  version keeps being served. A people share is served at once.

## 13. Sharing complete skills (PRs 5, 6 and 7)

A shared skill is its whole folder. The wire format grows one optional
field:

```json
{ "files": [
  { "path": "SKILL.md", "content": "---\nname: weekly-report\n…" },
  { "path": "assets/logo.png", "content": "iVBORw0…", "encoding": "base64" }
] }
```

- `encoding` is omitted for UTF-8 text, so a text-only bundle has the same
  canonical bytes and the same hash as before. Every skill already shared
  keeps working. A golden test pins existing hashes.
- Base64 is strict and canonical; sizes are checked on the decoded bytes.
- The app declares the format it understands with a request header,
  `X-Skills-Format: 2`. Without it the server does not list bundles that
  need it, so older versions of the app never see a skill they would reject.
- The server applies the rules of section 6.2. Its admin console shows every
  file as plain text or, for images, as a preview; scripts are expanded by
  default, so nobody approves code without seeing it.
- The app validates with `layout.rs` before sharing and after downloading,
  and checks the content against its hash.
- **Before Use**, the detail view shows a skill's scripts with a notice.
  This matters most for people shares, which no admin reviews.

## 14. Tests (written first)

PR 1: the existing suites pass unchanged.

PR 2:

- Migration: each JSON record becomes a valid folder plus sidecar; a second
  run changes nothing; a name collision gets `-2`; a failing record stays.
- `layout.rs` refuses: `..`, absolute paths, symlinks, hidden files, case
  duplicates, files outside the four roots, depth over 3, a disallowed
  extension, a `.exe` renamed to `.png`, a PNG/ZIP polyglot, an SVG, NUL
  bytes, a BOM, a secret in a script, every size limit.
- Import: zip slip, symlink entries and an oversized zip are refused with
  nothing written.
- Writes are atomic and `0644`; quarantine is set on macOS.

PR 3:

- A forced skill with references, scripts and assets: the block holds
  their paths, sizes and binary marks, the directory, and no file content.
- The catalog lists connected local and adopted team skills, never a
  disconnected skill, not adopted, pending, rejected or hidden; it is identical
  across two requests; hostile descriptions come out neutralized.
- `load_skill` refuses an unknown key, a disconnected skill, a path not in the
  index, a binary file, and a team skill revoked after the catalog was built.
- A loaded skill is recorded and still in the context after the replay
  window; "already loaded" for forced and recorded skills.
- No skills: no catalog message and no tool.
- Switch: a sidecar without the field reads as on; toggling it leaves the
  bundle hash unchanged; off removes the skill from catalog, tool and
  record, and the picker still turns it on.
- `activating_a_skill_cannot_change_tools_permissions_or_model` covers a
  catalog, a tool load and a recorded skill.

PR 4:

- The sync downloads no bundle. Use downloads and adopts; Stop using
  removes both. An adopted skill gets a new served version; an unserved one
  is purged with its switch state.

PR 7:

- A text-only bundle hashes exactly as before (golden hashes).
- Binary files round-trip through base64; non-canonical base64 is refused.
- Requests carry `X-Skills-Format: 2`.
- Decision table: every cell of the `SkillScript` row, plus
  `chat_allowable`; an allow for ordinary commands on the grant does not
  cover a skill script, and an allow for one skill does not cover another.
- Script guard: a command naming another person's team skill folder is
  `SkillScript` (also with different case and through a symlinked path);
  one naming the user's own skill is `RunCommand`.
- Outside-content guard: no skill load marks the conversation (section
  11.2).

Renderer: the switch (`role="switch"`, label, calls `skills_set_connected`),
Use / Stop using, the file list in the form, and the scripts notice before
Use.

## 15. Open questions

1. Whether **Use** also turns the skill on in the current conversation, as
   it does today.
2. Whether a people share that changes after Use needs Use again before the
   model can load it. Proposed: no, as today; the skill shows "updated".
3. The size limits of section 6.2, to agree with the server.
4. Whether the composer shows the skills the model loaded (section 9) and
   lets the user unload them.
5. Whether team `name`s are unique per org. If so, the `-2` keys never
   happen.
6. Whether another person's script runs without asking in Full access
   (proposed, like every action outside the always-ask list) or asks at
   every level.
7. Whether team skill text needs a protection of its own once team
   scripts land (PR 7), and how it holds while the skill stays loaded.

## 16. Out of scope

- Reading skill folders from other clients (`~/.agents/skills`,
  `.claude/skills`) and skills scoped to a workspace folder.
- Running scripts anywhere but through `run_command`, and a sandbox for it.
- Arguments for a skill (`$ARGUMENTS`) and running a skill in a sub-agent.
