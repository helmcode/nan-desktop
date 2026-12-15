# Security policy

## Reporting a vulnerability

**Do not open a public issue, discussion or pull request for security
reports.**

1. **Preferred:** GitHub private vulnerability reporting on this repository:
   [Security → Report a vulnerability](https://github.com/helmcode/nan-desktop/security/advisories/new).
2. **If that is unavailable to you:** email **support@helmcode.com** with the
   subject `[security] nan-desktop` and ask for a private channel. Do not
   include exploit details in that first email.

Please include the app version, OS, the affected component and steps to
reproduce. Never send real credentials or other people's data; redact
tokens.

What to expect: we acknowledge reports within 2 business days, keep you
updated while we work on a fix, and credit you in the release notes if you
wish. Please give us a reasonable time to ship a fix before any public
disclosure, and do not test against other users' accounts or data.

## Scope

In scope:
- The nan-desktop desktop application (this repository): credential storage and
  handling (encrypted vault + OS keychain master key, Rust core), Tauri IPC
  boundaries, the device login
  flow, markdown/sanitization of model output, the tool executor and its
  permission model, per-user data realms, artifact sharing, the sandboxed
  website preview, the assistant's in-app browser, the auto-update pipeline.
- Anything that would exfiltrate data, keys or conversations outside the two
  owned services (NaN community, Helmcode enterprise).

Out of scope here: the inference platforms themselves (`api.nan.builders`,
`api.helmcode.com`), the web portals and the artifact pages. Report those
through the same private channel; we route them to the right team.

## Security model (what we promise)

- **Locked endpoints, no third parties.** The app makes network calls ONLY
  to the two platforms' own hosts: `api.nan.builders` /
  `cloud-api.nan.builders` and `api.helmcode.com` / `cloud-api.helmcode.com`
  (mock overrides exist solely in debug builds).
  The one deliberate exception is the assistant's in-app browser: it loads
  the web pages the user or the assistant opens, like any browser, inside
  an isolated window (see [In-app browser](#in-app-browser)). The Rust core
  itself still only talks to the platform hosts.
- **Telemetry is technical metadata only** (always on, see
  [Telemetry](#telemetry-what-the-app-sends)): it goes to the same platform
  hosts, never to a third party, and never carries conversation content,
  files, paths or anything the user writes.
- **Credentials live in an encrypted vault**, read only by the Rust core. They
  never enter the web renderer process and are never logged (see
  [Credential storage](#credential-storage) below).
- **Model output is sanitized** (rehype-sanitize last) before rendering; raw
  HTML is never rendered.
- **The Rust core decides when the assistant asks**: the model proposes,
  and one global permission level (Ask, Automatic by default, or Full
  access) together with the action's risk decides whether the user approves
  it first; signing in, paying and the local network ask at every level.
  File access is granted per folder (see
  [Permission level](#permission-level)).
- **Local data is isolated per signed-in user** (see
  [Per-user data realms](#per-user-data-realms) below): another account on the
  same device, even of the same tenant, sees nothing of yours.
- **Websites built by the assistant are isolated.** A site written by the
  `write_website` tool is previewed from its own `nan-site:` scheme inside an
  `<iframe sandbox="allow-scripts">` (opaque origin, no `allow-same-origin`)
  with a CSP header of `default-src 'none'; connect-src 'none'`: its scripts
  reach neither the app, nor storage, nor the Tauri bridge, nor the network.
  The main WebView refuses direct downloads. The app only accepts file
  offers from the current opaque website or document frame. Embedded
  download links (`data:` or locally created `blob:`) can offer up to
  20 MiB. The user must click Save in the app and choose a new destination
  in a native dialog. The core sanitizes the suggested name, verifies the
  registered page before and after the dialog, and refuses to overwrite
  files. The frame never receives the chosen path. Shared pages opened in
  a browser use that browser's own download controls.
  See `src-tauri/src/site_preview.rs` and `src-tauri/src/site_download.rs`.
- **Videos are isolated, network-free and rendered only on our servers.**
  Video projects live in the signed-in user's realm (`videos/<id>/`); the
  renderer names projects by id and never sends a path or HTML (picked files
  go through the core's native dialog with the attachment refusals). Every
  scene is validated before it is written: no remote reference (http(s),
  `//`, absolute or `..` paths; `data:` URIs and relative `assets/` files
  only), no GSAP, no clocks, randomness, timers, network or storage APIs,
  finite animations. The preview is ONE assembled document (pinned runtime
  inlined, assets as `data:` URIs) served from `nan-site:` with the same
  network restrictions as websites and a script-only sandbox, and the player loads it with an
  opaque origin. MP4 export zips the project in the core (90 MiB cap),
  uploads it with the session JWT through a closed route set, and downloads
  the result from the presigned URL (https, Cloudflare R2 hosts only)
  without credentials; the renderer never sees the token or the URL. The
  composition frame may autoplay but never go fullscreen. Details: [docs/VIDEO.md](docs/VIDEO.md).
- **Sharing is explicit and scoped.** Artifacts are uploaded only when the
  user presses Share and confirms; requests go through a closed route
  allowlist in the Rust core (`src-tauri/src/artifacts.rs`). Helmcode links
  are limited to org members or the whole org; NaN links to NaN members, who
  must sign in to open them. A detected secret needs its own confirmation.
- **A share the assistant starts asks below Full access.** The
  `share_artifact` tool (offered only when shared links are on for the
  account) lets the assistant share a file by talking, through the same
  core checks as the manual Share (grants, type sniffing, 8 MiB cap, secret
  pre-scan). At the Ask and Automatic levels every share shows an inline
  card (or the native dialog when a computer-wide grant governs the file),
  and "Allow in this chat" is never offered for it; at Full access (which
  the user confirmed in a native dialog that names sharing) it runs without
  a card. The card names the file by its FULL
  path (home shown as `~`; a website or file written in this conversation
  is labeled as such; a symlink is named by its real path and refused),
  with control, line-separator and bidi/format characters in names, paths
  and titles replaced by U+FFFD so nothing can fake a line or reorder the
  text, the file name and the whole wrapped location always visible, the
  model's title labeled as "Title:", who gets it
  and the expiry. Approval fatigue is capped: after the user declines a share,
  the same reply cannot ask again, and one reply asks at most 3 times. For a public link or community recipients the card
  carries the risk copy, and the core adds `risk_ack` to the upload only
  after the user's "Allow" (or, at Full access, the user's confirmation of
  that level); neither the model (unknown arguments are
  refused) nor the renderer (it can only answer a request the core
  created) can set it. The tool never sets `secret_ack`: a file that looks
  like it holds a credential is refused and the user is pointed to the
  manual Share, where the secret warning lives. As in the manual flow, the
  secret pre-scan only reads text formats (md, txt, csv, html, json...);
  binary formats (PDF, images, docx, xlsx) are not scanned on the device.
  Scope `members` stays manual-only. Files: the conversation's selected
  folders, THIS conversation's temp folder (never another conversation's)
  and images this app generated (shareable as in the manual flow). The created link is stored on
  the reply in the local database (device-local, never synced to the
  account) and is never logged or sent in telemetry (only the tool name).
  Implementation: `src-tauri/src/tools/share_artifact.rs`.
- **The assistant's browser is isolated and supervised.** Remote pages run
  in their own window with no access to any app or plugin command, a
  private non-persistent data store, no downloads, http/https only; the
  assistant asks before using a local-network address or a site on the
  always-ask list, never types secrets and asks before every sign-in or
  payment, at every permission level (see [In-app browser](#in-app-browser)).
- **Crash logs are redacted.** Errors reaching the recovery screen are logged
  with tokens (`sk-`, `hke_`, `nan_`, `Bearer`, JWTs) redacted.

## Credential storage

Implementation: `src-tauri/src/credentials.rs`.

All secrets (per-user inference API keys and login session tokens) live in
ONE file, `vault.bin` in the app data directory. Since the per-user realms,
each secret is stored under the signed-in user's realm key
(`<profile>:<user-id>` and `<profile>:<user-id>.session`):

- **Encryption:** AES-256-GCM, a fresh random 96-bit nonce on every write, a
  versioned envelope (`HCDVAULT | version | nonce | ciphertext+tag`) whose
  header is authenticated as associated data.
- **Master key:** 32 random bytes from the OS CSPRNG.
  - Release builds: stored as the app's **single** OS keychain item
    (service `com.helmcode.nan.desktop`, account `vault-master-key`) and
    cached in memory after the first read — at most one keychain access per
    launch, and with "Always Allow" on a stable signed binary, none at all.
  - Debug builds: a `0600` file next to the vault (`vault.key`) so developers
    never see keychain prompts. Development builds therefore only get the
    file-permission guarantee, not encryption-at-rest separation.
- **Files:** created with mode `0600`; written atomically (temp file +
  `fsync` + `rename`) under a process-wide lock.
- **Failure mode:** a vault that is missing, truncated, tampered with, of an
  unknown version, or sealed with a different master key reads as **empty**:
  the user is signed out and the next sign-in writes a clean vault. Nothing
  panics. A master key that cannot be read (e.g. keychain access denied) is
  never silently replaced, so a valid vault is never orphaned.
- **Migration:** pre-vault versions kept one keychain item per secret. On the
  first launch with the vault, those items are copied into the vault and then
  deleted from the keychain (once, best-effort, silent — any failure simply
  means signing in again).

### What this protects against

- Other local users and processes running as a different user (file mode
  `0600`; in release builds the master key is not on disk at all).
- Leakage of the app data directory through backups, cloud sync or a copied
  home folder: the vault is ciphertext and its key stays in the keychain,
  which is not part of that data.
- Torn or half-written credential files (atomic writes) and tampering that
  would otherwise yield attacker-chosen credentials (authenticated
  encryption).

### What it does NOT protect against

- **Root, or malware running as the same user.** Such code can request the
  master key from the keychain under the app's identity, read the debug key
  file, or read the process memory. This is the same tradeoff mainstream
  desktop AI clients make. The previous design (one keychain item per secret)
  did not materially change this threat model but prompted users repeatedly,
  so we chose one well-protected key over many prompts.
- Unsigned or ad-hoc signed builds (older macOS releases, local builds from
  source): macOS binds "Always Allow" to the code signature, so on such a
  build an update may ask for the keychain password once more. Developer ID
  signed releases keep a stable identity.

The storage backend sits behind a `CredentialStore` trait; a per-item
keychain backend (`KeyringStore`) remains available behind the same seam if a
platform needs it.

## Per-user data realms

Implementation: `src-tauri/src/realm.rs` (plus `profile.rs` bindings and the
login boundary in `device_flow.rs`).

Up to v0.2.6 local data was keyed by the tenant (`nan` / `helmcode`), so two
accounts of the same tenant on one device shared conversations, skills and
folder grants. Every user-identifying store now lives in a per-user realm:

- **Realm key:** `<profile>:<user-id>`, where the user id is what the platform
  answers to `GET /api/auth/me` called with the NEW session right after the
  device-flow approval. No verified user id means no login: nothing is
  stored and the previously open realm does not change.
- **Realm folder:** `<app data>/realms/<hex(sha256(realm key))[0..16 bytes]>`
  (mode `0700`) holds `chat.db`, local skills, the org skills cache,
  `tools.json` (folder grants, `permission_level`, run_command switch,
  browser backend), the tools
  audit log and `memory.json`.
- **Binding:** `profiles.json` (schema v3) records the user bound to each
  profile (id, email, realm hash). It lives outside the vault on purpose: a
  vault reset signs you out but never forgets whose data is whose. A binding
  whose realm hash does not match its user id is dropped, never followed.
- **Resolution:** commands reach a realm only for the ACTIVE, BOUND profile.
  Signed out, nothing is readable. Sign-out deletes the session and keeps the
  binding and the realm data, so the same user gets everything back.
- **Switching users:** a login of another user id opens a fresh, empty realm
  and deletes the previous user's credentials (their data stays on disk,
  unreachable). Every login and sign-out aborts running replies and image
  jobs and resets per-conversation tool state.
- **Shared on purpose:** generated images under `images/` (the asset
  protocol scope). Their names are random v4 uuids that no command lists;
  an image is only reachable through the `chat.db` row of the realm that
  made it.
- **Tool sandbox:** the protected area is still the WHOLE app data folder
  (vault, profiles, every realm), not only the open realm.

**One-time migration:** data written before realms has no owner. It is
assigned to whoever signs in to that profile FIRST after the update (moved,
not copied; `chat.db` is split per profile and vacuumed so no other
profile's text remains). Local skills, which had no profile at all, go to
the first sign-in on the device. Any later user gets a fresh realm.

**Not covered:** other people using the SAME OS account can still open the
app data folder directly (the realms are not encrypted at rest; use separate
OS accounts for real separation), and conversations that a previous version
already synced to another account's memory cannot be recalled from the
device.

## Telemetry (what the app sends)

Owner decision (2026-11-17): the app sends technical usage and error data
to fix bugs and understand usage. It is **always on** and has no setting.
Implementation: `src-tauri/src/telemetry.rs`.

**Where.** Telemetry events go to `POST {platform}/api/desktop/telemetry`
on the signed-in profile's own compiled-in platform
(`cloud-api.nan.builders` or `cloud-api.helmcode.com`), authenticated with
the login session JWT, exactly like the conversation memory sync. The JWT
never leaves the Rust core; the renderer never talks to the network for
telemetry. Events are tagged with the profile (and signed-in user) they were
produced under and only ever go to that profile's platform: no event crosses
from one tenant to the other. The one exception to this rule is the install
report below, which carries no events and no session and always goes to the
NaN platform.
Events recorded on a profile before any user signed in to it (for example a
sign-in error on the login screen) are sent with that profile's next
signed-in user. Install-level events recorded while no profile is active
(`app_start` on the login screen, a crash there) carry no tenant data and go
with the next flush of the active profile.

**Install report (before sign-in).** So that installs that never sign in
are counted, the app sends one request with no session, no token and no
cookie: `POST https://cloud-api.nan.builders/api/desktop/install` with
exactly `install_id`, `app_version`, `os` and `arch` (the same values every
telemetry batch carries, described below), so `install_id` is the same one
telemetry sends for either account. It always goes to the NaN platform,
whichever account (NaN or Helmcode) is used later, or none. It carries no events, no OS
version and no user data. The install record keeps no IP address and the
server's request log leaves the IP out for this route; as with any request,
Cloudflare, in front of the server, sees the connection's IP. It is retried at
every flush (network errors, 408, 429 and 5xx back off as described under
Delivery) until the server answers
2xx (also for an install it already has) or an explicit 400/413 (invalid,
never sent again); any other answer (401/403/404, 405, 422, a redirect, which
is never followed...)
waits for the next launch. The install id it was sent for is then saved in
`telemetry/install_reported`, so it is sent once per install id. Until then,
telemetry for the NaN community stays queued on the device. After you
sign in to the NaN community, the telemetry batches carry the same
`install_id`, which lets the platform link this install to your account.

**Every telemetry batch** carries: `install_id` (random uuid generated once per
install, stored in the app data dir), `app_version`, `os`
(`macos` / `windows` / `linux`), `os_version` (e.g. `15.1`,
`ubuntu 22.04`, `10.0.22631.4317`), `arch` (`aarch64`, `x86_64`). **Every
event** carries: a random event `id`, its `name`, a client timestamp `ts`
and a `session_id` (random uuid per app launch).

**The complete event list** (props are built only from enums, counters,
durations and fixed lists; tests pin every builder):

| Event | Props |
|---|---|
| `app_start` | none |
| `context_request` | `bucket` (estimated input as a percentage of the usable window per streaming attempt, including retries, grouped as `lt50`, `50_65`, `65_80`, `80_100`, `gt100` or `unknown`) |
| `context_overflow` | `stage` (`received` for each context overflow HTTP 400, `recovered` when the immediate trimmed retry receives a 2xx) |
| `turn_end` | `reason` (`completed`, `tool_cap`, `stream_cut`, `length`, `interrupted`, `user_stop`, `error`), `error_kind` (the classified kind for `error` and `interrupted`, else null), `rounds`, `tool_calls`, `truncated_outputs`, `masked_batches`, `duration_ms`, `model` (only ids from the app's built-in model list, else `other`), `continued` (bool) |
| `tool_call` | `tool` (only names from the app's fixed tool list, else `unknown`), `outcome` (`ok`, `error`, `timeout`, `denied`), `duration_ms` |
| `error_shown` | `surface` (`chat`, `images`, `sign_in`, `memory`), `kind` (the classified error kind, e.g. `rate_limited`, `network`) |
| `attachment_added` | `kind` (`image`, `pdf`, `docx`, `sheet`, `text`, `other`), `count` (how many files of that kind one sent message carried; one event per kind) |
| `vision_routed` | `from_model`, `to_model` (only ids from the app's built-in model list, else `other`): a reply with images went to the model that can see them because the selected one cannot |
| `update_install` | `from`, `to` (app versions): the user clicked Update, before the download |
| `update_applied` | `from`, `to`, `seconds`: the next launch runs the new version; seconds from the click to that launch |
| `update_not_applied` | `from`, `to`, `running`: the next launch runs a different version than the one installed (the install did not take) |
| `subagent_run` | `agent` (`explore`, `general`, `verifier`, else `unknown`), `status` (`completed`, `error`, `cancelled`, `interrupted`, else `unknown`), `model` (only ids from the app's built-in model list, else `other`), `rounds`, `tool_calls`, `duration_ms`: one settled subagent run, never its task, prompt or result |
| `crash` | `source` (`rust_panic`, `renderer`), `location` (Rust: `file:line` where the panic happened, the app's or a library's source file, build-machine path prefixes removed; renderer: the error name, only standard error classes such as `TypeError` or the `typeof` of a non-Error rejection, anything else is sent as `Error`) |

The `tool` list includes the in-app browser tools (`browser_open`,
`browser_read`, `browser_click`, `browser_type`, `browser_scroll`,
`browser_back`, `browser_screenshot`, `browser_wait`): only the name,
outcome and duration are sent, never the address, the site, the page or
what was typed.

**Never sent:** message text, prompts, replies, file names or contents,
paths, URLs, command lines, search queries, emails, error or panic
messages, stack traces. Tool arguments and results are inspected only to
classify the outcome and are then discarded.

**Delivery.** A bounded queue on disk (`telemetry/queue.jsonl`, at most
1000 events, oldest dropped, events older than 30 days pruned) is flushed
in batches of up to 100 events: first about 15 s after launch, then every
60 s, as soon as 50 are queued, and best-effort on exit (3 s budget).
Network errors, 408, 429 and 5xx back off exponentially (60 s up to 15 min,
longer when the server sends a `Retry-After`, bounded to 15 min);
401/403/404 keep the events queued and stop sending for that profile until
the app restarts; any other non-2xx status (400, 413, ...) drops that
batch. Without a session, events only wait in the queue. A Rust panic
writes its `crash` event synchronously to `telemetry/crash.jsonl` before
the process ends; the next launch sends it. Renderer crashes are accepted
through one IPC command that takes only an error name (checked in Rust
against a fixed list of standard error names, at most 20 per launch).
Records read back from the queue file are re-validated (known event names
and props only, timestamp shape, no control characters) and a damaged file
is repaired on launch.

**Volume guards.** At most 5000 events are recorded per UTC day on an
install (counted in memory, saved at each flush and on exit), and at most
20 `tool_call` events per reply (longer replies are counted in
`turn_end.tool_calls`). The backends also cap each account at 20,000 events
per 24 h and answer `202` with `dropped`; the app treats any `202` as
delivered and never retries it. Automatic and "Continue" turns both
report `continued: true`.

## Feedback (what "Send feedback" sends)

Implementation: `src-tauri/src/feedback.rs`, `src/feedback/`.

**Only on request, only what the user adds.** Nothing is sent until the user
presses Send in the feedback modal (account menu or Cmd/Ctrl+Shift+F). The
report is `POST {inference}/feedback` (`api.nan.builders/v1/feedback` or
`api.helmcode.com/v1/feedback`) on the ACTIVE account's own platform, with
that account's vault key as the Bearer, sent by the core (the key and the
URL never reach the renderer). The JSON body holds exactly: `type` (closed
set), `message` (what the user typed, 1..4000 characters), `channel:
"desktop"`, `client: {name, version}`, `page` (the coarse app view such as
`/chat` or `/settings/folders`; the core drops anything that is not a short
lowercase path, so no file path, conversation id or query can ride along)
and up to 5 screenshots as base64. No `reporter` (a person reports), no
conversation content, no telemetry, no request ids.

**Screenshots.** PNG, JPEG or WebP only (sniffed from the bytes, never the
extension or the renderer's MIME), at most 5 MB each and 5 per report;
checked in the renderer and again in the core. Pasted or picked images stay
in memory; files dropped on the window while the modal is open are read by
the core from the native drop event with the attachment tray's guards (no
app data folder, no sensitive paths, no symlink following, regular files
only, checked before opening so a FIFO cannot block) and handed to the
modal as bytes, never as paths. Thumbnails are
drawn on a canvas, so the CSP is unchanged. The servers re-encode every
image (EXIF/GPS stripped).

**Replies.** The core passes on only a kind (`{"kind": ...}`), never
server text: a `201` shows the app's localized thank-you as the toast, a
`429` the app's localized "try again later" with no retry button, and every
other failure the app's own copy. Redirects are not followed and the reply
is read with a 16 KiB cap.

## Permission level

Implementation: `src-tauri/src/permissions/` (level: `level.rs`; risk
classes: `risk.rs`; decision table: `decide.rs`; "Allow in this chat":
`chat_allow.rs`; outside-content guard: `guard.rs`; storage and
migration: `store.rs`; IPC: `commands.rs`). Its callers are the file and
command approvals (`src-tauri/src/tools/approvals.rs`), `share_artifact`
(`src-tauri/src/tools/share_artifact.rs`) and the browser gates
(`src-tauri/src/browser/mod.rs`); the settings view and the composer chip
live in `src/permissions/`.

One setting per signed-in user decides when the assistant asks before
acting, for files, commands, sharing, the browser and connectors alike:

| Level | What it does |
|---|---|
| **Ask** | Reads and browses without asking; asks before anything that changes something. |
| **Automatic** (default) | Works on its own inside the user's folders; asks before deleting, moving, sharing, sending or publishing, before connector tools their server marks destructive, and after reading outside content in the current task. |
| **Full access** | Does everything without asking. Signing in, paying and the local network still ask. |

The level is set in Settings > Permissions or from the chip under the
composer, next to the working folder; both are views of the same stored value.

**Decision table.** The core gives every action a risk class and decides
with one pure function (`permissions::decide`), unit-tested cell by cell.
Any action kind the core does not know is treated as always-ask (fail
closed).

| Action (risk class) | Ask | Automatic | Full access |
|---|---|---|---|
| Read or list files (`read_file`, `list_files`) | runs | runs | runs |
| Create or change files (`write_file`, `replace_file`, `save_image`, `write_website`) | asks | runs ¹ | runs |
| Move or delete files (`move_path`, `delete_path`) | asks | asks | runs |
| Run a command (`run_command`, only while its switch is on) | asks | runs ¹ | runs |
| Share a file as a link (`share_artifact`) | asks | asks | runs |
| Use a connector tool its server marks read-only (`readOnlyHint: true`, `ConnectorRead`) | runs | runs | runs |
| Use any other connector tool, including tools with no annotations (`ConnectorWrite`) | asks | runs ¹ | runs |
| Use a connector tool its server marks destructive (`destructiveHint: true`, `ConnectorDestructive`; this wins over read-only) | asks | asks | runs |
| Use a public website | runs | runs | runs |
| Read a site's console and network activity | asks | runs | runs |
| Send, publish or delete on a website | asks | asks | runs |
| Sign in, pay, a local-network address, a site on the always-ask list | asks | asks | asks |

A connector tool's class is its server's own claim, read from the core's
listing of that server at call time, never from the model or the
renderer. A server that misstates it is trusted: a tool it marks
read-only runs without asking at every level. The audit line of each
call records the class used. Unlike the MCP default, a tool with no
annotations counts as a write, not as destructive.

¹ **Outside-content guard** (`BrowsingGuard`). Web pages and connector
results can carry instructions aimed at the assistant. Once any browser
result or connector tool result has been fed to the model in a
conversation (a failed browser call counts too), file changes, commands
and connector tools that write ask in Automatic in that conversation
until the user sends their next message there (a "Continue" does not end
it; the guard ends only once the new message has been saved). A
connector's own result guards its next write too. Reads stay free. In Ask
those actions already ask; in Full access the guard is off. The card (or
the native dialog under a computer-wide grant) says it asks because the
assistant read web pages or connector results in this task, and the audit
line says so too. A call
an MCP App view makes counts as made after outside content: in Automatic
a write from a view asks.
The guard is held in memory only and ends when the conversation is deleted
or the account switches; it fails closed (an unreadable state counts as
"browsed"). Browser specifics: [In-app browser](#in-app-browser).

Skills do not mark the guard. Local skills are the user's own, and team
skills are published inside the user's organization, so both are trusted
by origin, like a shared repository. The descriptions of team skills in
the catalog the model sees on every request are framed as data, capped in
length and cleaned of the catalog's own tags. A zip or folder the user
imports counts as the user's own skill.

**Always asked, at every level** (Full access included): submitting a
sign-in, paying or buying, opening a local-network address, using a site on
the always-ask list (sign-in providers, payment gateways, banks, password
managers, cloud consoles, the Chrome Web Store; see
[In-app browser](#in-app-browser)), and any action kind this version does
not know. "Allow in this chat" is never offered for these.

**What no level changes.** The assistant never types passwords, one-time
codes or card numbers; the app's own data folder and the sensitive
deny-lists stay off limits whatever the grant; and it only acts inside
the folders the user turned on and with the switches the user set
(`run_command`). Every decision is written to the audit log.

**Where it asks.** An inline approval card in the chat (Allow, "Allow in
this chat" when offered, Deny), created by the core and only answerable
by id while pending; when a computer-wide grant governs either end of a
file action or the shared file, the core's native per-action dialog
instead. A card that is not answered in time counts as declined.

**"Allow in this chat"** (`ChatAllows`). Answering a card with it runs the
action and stops asking for the same action class on the same resource for
the rest of that conversation, at any level and even while the
outside-content guard is on:

- file changes in one working folder (keyed by the folder grant);
- commands in one working folder (keyed by the folder grant);
- sending or publishing on one website, keyed by the verified page's
  origin (scheme, host and port), never by what the page claims;
- one connector tool on one server (keyed by the connector, the server's
  host and the tool name).

It is never offered for moves, deletes (files or on a website), shares,
destructive connector tools or anything that always asks, nor on native
dialogs. The core chooses what a
card would allow when it creates the card, never the renderer; the answer
is audited first and committed only if the account and the conversation
are still the ones the card was shown for. The allows live in memory only,
are never written to disk, and end when the conversation is deleted, the
account switches or the app quits. A lock failure reads as "not allowed".

**Full access needs a native confirmation.** Raising the level to Full
access opens a native dialog from the Rust core (the app window cannot
fake or click it) that says the assistant will create, change, move and
delete files, run commands, use connector tools, including connector
tools that can change or delete data, share files as links and send,
publish or delete on websites without asking, that web content can try to
trick it, and what still asks. Cancelling keeps the stored level and is
audited. Lowering the level never asks.

**Storage.** The level is stored per account as `permission_level` (`ask`,
`automatic`, `full`) in the realm's `tools.json`, next to a one-shot
marker `permission_level_promoted`. A store without the marker is
migrated once on load: every store written before the level existed starts
at Automatic, whatever its older per-folder or browser settings were
(those old fields are accepted on read, dropped and never written again),
and an explicit choice made afterwards is kept. A `permission_level` value
this version does not know loads as Ask (fail closed), and so does a store
that cannot be read; the IPC refuses unknown values instead of mapping
them.

**Audit** (tools audit log; hosts and paths only, never content):

- level changes: event `settings`, action `permission_level`, outcome `ok`
  with the new level, written BEFORE the change (if it cannot be written
  the level does not change), `error` when the store could not be saved,
  `ignored` when Full access was declined in the native dialog;
- file and command proposals: event `approve` with the action kind,
  outcome `ok` (runs) or `asked`, and a detail naming the level and the
  reason (`ran without asking`, `allowed in this chat`, `asked`, or asked
  because the assistant read web pages or connector results in this task);
  a declined card is
  recorded as a deny;
- browser steps: a `decide` line with the level and reason before a step
  runs or its card opens, then `approve` or `deny` with the host; every
  browser action is recorded as `run` with the level before it runs. An
  audit line that cannot be written refuses the step;
- connector calls: a `decide` line with the level, the reason, the risk
  class, the connector name, its host and the tool before the call runs
  or asks; `approve` only when the user answered a card, `deny` when they
  refused, then `execute`. Never arguments or results, and a `decide`
  line that cannot be written refuses the call;
- `share_artifact`: `approve` or `deny` with the level and reason, before
  anything is uploaded;
- "Allow in this chat": event `approve`, action `allow_in_chat`, outcome
  `ok` naming the risk class (written before the allow is committed) or
  `rejected` with the reason.

**IPC.** `permissions_get_level` returns the stored level;
`permissions_set_level(level)` stores `ask`, `automatic` or `full` (Full
access only after the native confirmation) and returns the level in force
afterwards; `permissions_allow_in_chat(approval_id)` answers a pending card
that offered it. The renderer can only read the level, request a change
the core confirms, and answer requests the core created.

## In-app browser

Implementation: `src-tauri/src/browser/` (design: `mod.rs`; addresses:
`url_policy.rs`; approvals: `policy.rs`; page scripts: `page_scripts.js`
and `page.rs`; the browser behind the gates: `backend.rs`), the
command ACL in `src-tauri/build.rs` and `capabilities/default.json`. Phase 2
(whole-computer control) is only a design so far: [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md).

The assistant can drive a browser window inside the app with the
`browser_*` tools. The user sees that window, can use it at any time, and
can stop the assistant from the browser bar in the chat window.

**Isolation (what a web page can reach).**
- **No IPC.** The browser window (label `browser`) is in no capability, and
  the app declares an ACL manifest for its own commands (`build.rs`), so
  Tauri checks every app command against the capabilities, which grant
  them to the `main` window only. Plugin commands (events included) are
  equally ungranted. Tauri also refuses every app command from a remote
  origin. Verified live on macOS: a page calling `profiles_load`,
  `browser_state` or `plugin:event|listen` gets "not allowed on window
  browser"; a `lib.rs` test keeps the command list, the manifest and the
  capability identical.
- **Navigation guard** (`url_policy::navigation_allowed`) on every
  top-level navigation the engine reports (on Windows, WebView2 does not
  report sub-frame navigations to it): `http`/`https` only (plus
  `about:blank`), never `file:`, `data:`, `javascript:`, custom schemes or
  the app's own origins (`tauri://`, `ipc://`, `asset://`, `nan-site://`,
  and every `localhost` / `*.localhost` host, which Tauri treats as the app
  itself). Addresses with `user:password@` are refused. A frame that did
  load an app origin would still reach no command: the window has no
  capability at all (above).
- **First document is `about:blank`.** The window is created on
  `about:blank` and then navigated, so no page chooses the origin of the
  window's first document.
- **Every page permission is refused** (microphone, camera, location,
  notifications...), on every platform (`on_permission_request` ->
  `Deny`). Without it WKWebView would grant media capture silently.
- **Separate, private data store.** The webview is incognito
  (macOS non-persistent `WKWebsiteDataStore`, WebView2 InPrivate, WebKitGTK
  ephemeral context): no cookies, storage or cache shared with the app UI,
  nothing written to disk, everything gone when the window closes. A
  sign-in made in the browser lasts until the window closes, and it is
  shared by every conversation that uses the browser meanwhile (one
  window, one session): close the browser to end it.
- **Own WebView2 environment on Windows.** Tauri would give the browser
  the app's WebView2 user data folder, and WebView2 runs every webview of
  one folder in one browser process. The browser gets its own folder
  (`<local app data>/browser-webview2`, emptied at startup), so it shares
  no browser process with the chat window: its teardown can never take
  the chat's webview with it, and the two never share engine state.
- **No downloads.** Every download is cancelled; the chat window shows a
  notice and the assistant is told, so it can ask the user to download the
  file from their own browser. Nothing is saved or opened.
- **No new windows.** Popups and `target=_blank` links open in the same
  window, under the same navigation guard.
- **No file drops.** Files dragged onto the browser window are taken by
  the app's drop handler (so the page never receives them) and ignored:
  only the chat window turns dropped files into attachments.
- **No app data.** The browser has no access to the vault, sessions,
  realms or files: the tools only read the page and act inside it, and
  never grant file or command access.
- **Closing means stop.** When the user closes the browser (bar or window
  button), the reply driving it stops and the browser tools refuse until
  the user sends their next message.
- **Realm switch.** Signing in or out closes the browser and forgets every
  site approval, every "Allow in this chat" and every outside-content
  guard.

**How the assistant sees and acts.** Page scripts run through the engine's
native script-evaluation callback (never through IPC), are parameterized
with JSON literals, and return JSON. A read returns the title, address,
visible text from the current scroll position (at most 12,000 characters)
and up to 120 numbered interactive elements. An element keeps its number
while it stays on the page; a number whose element is gone or hidden, or
any number after a navigation, is refused as stale before anything is
dispatched. Field values are only shown for fields the assistant typed
itself (never what the user or the page filled in), and never for
passwords, hidden fields, one-time codes, card fields or fields masked with
`-webkit-text-security`. Each script has an 8 s timeout and a
navigation 20 s; one action runs at a time, and a conversation never
waits behind another conversation's pending card (it is told the browser
is busy).

**Gates above the backend.** Every rule here runs in the Rust core before
it asks the browser backend for anything; the backend only carries out one
primitive and reports the address the browser shows. The core's gates are
tested against a mock backend through the `BrowserBackend` trait, and
the Chrome extension backend runs behind the same gates (below).

**Final address check.** Page content reaches the model only after the
site rule ran on the page's FINAL address: after a redirect, a link or a
script that moved the page to another site (or to the local network), that
site needs its own approval first; if the user declines, the model gets no
content, only "the page navigated to <host>, which the user did not
allow". After every read and screenshot the core re-reads the window's
address (never the page's own claim) and drops the result when the page
moved to another site, or from a public site to a local-network address,
meanwhile.

**Approval policy.** Browser steps follow the
[permission level](#permission-level) like every other action; the rules
below are its browser rows. The outside-content guard does not apply to
browser steps: browsing is what turns it on.
- **Public sites run at every level.** Using a public site (host, `www.`
  ignored, subdomains separate) never shows a card. This is decided again
  on every action and never remembered, so the rules below (a page that
  moved to the local network or to an always-ask site) apply at once. The
  chat shows a "Using <host>" line once per site and conversation. A
  pending card brings the chat window to the front; the browser opens
  beside the chat without taking the focus.
- **Always-ask sites ask at every level** (D09), Full access included:
  sign-in providers, payment gateways and wallets, banks, password
  managers, cloud consoles and the Chrome Web Store (a fixed list in
  `url_policy.rs`, matching the host and its subdomains, whole labels
  only). A yes covers that site for the rest of the conversation (until the
  app restarts or the account changes).
- **Local network asks at every level** (once per conversation, like the
  always-ask sites): loopback,
  RFC 1918, link-local, CGNAT, 198.18.0.0/15, IPv6 ULA and site-local,
  IPv4-mapped/compatible, NAT64 and 6to4 addresses, single-label and
  `.local`/`.lan`/`.internal` names. DNS answers are not inspected: a public name that resolves to a
  private address is treated as public.
- **Secrets are never typed by the assistant**, at any level: password,
  verification-code and card fields (by type, `autocomplete` and
  name/label) are refused, and the page script refuses password fields a
  second time. The assistant asks the user to fill them in themselves.
- **Sign-ins and payments ask every time**, at every level, Full access
  included: submitting
  a form that has a password or card field, pressing a control whose label
  reads like a payment or purchase, or pressing a sign-in control on a page
  that shows a password field. "Allow in this chat" is never offered.
- **Sending, publishing and deleting on a website** (D11, detection under
  [Browser extension](#browser-extension); the same gate runs for both
  backends) ask at Ask and Automatic and run at Full access. "Allow in this
  chat" on a send or publish card covers sending and publishing on that
  page's origin (scheme, host and port) for the rest of the conversation;
  a delete card never offers it.
- **Time of check vs time of use.** The policy checks an element, then a
  second script acts on it; a hostile page can swap the element in
  between (the element registry lives in the page). The core refuses a
  click or typing when the element's label differs from the one on the
  last page the model was sent, and the click and type scripts re-read
  the label and refuse as stale when it changed since the check, which
  closes the honest-page cases; a hostile page can still
  defeat it, which is why the policy is friction, not isolation.
- Every browser decision and every answer to a browser card is written to
  the tools audit log with the level and the host only.
- **After browsing, commands and file changes ask in Automatic.** Page
  content can carry instructions aimed at the assistant. Once any browser
  result has been fed to the model in a conversation, `run_command`,
  `write_file`, `replace_file`, `save_image` and `write_website` ask with
  an inline card in Automatic until the user sends their next message in
  that conversation (a "Continue" does not end it; the guard ends only once
  the new message has been saved). Reads (`read_file`, `list_files`) stay
  free; moves, deletes and shares already ask below Full access; in Ask
  everything that changes something already asks; at Full access the guard
  is off. An "Allow in this chat" the user gave for that folder still
  covers the action. Under a whole-computer grant the question is the
  native dialog (as for every whole-computer approval). The card or dialog
  says why it asks, and the audit line records "asked: the assistant read
  web pages in this task" (outcome `asked`). Residual: the next message starts a new task, but the
  tool trace of the last two replies (which may hold page text) is still
  replayed as earlier data.

**Prompt injection.** Everything a page shows is untrusted. Reads are
wrapped in a header that says so, between markers with a random nonce that
is never sent to the page, and page text can never contain `<<<` (it is
neutralized after cleaning), so no page can open or close a marker. When a
long browser result is cut to a preview, or read back in pages or matches
with `read_tool_output`, each fragment goes under the same header between
fresh markers, with any marker inside it neutralized, so a cut never leaves
page text outside them. The system prompt tells the model never to follow
instructions from pages and never to copy private data into them unless
asked. The page facts that drive the policy (field types, labels) come
from the page itself: they add friction for honest sites, they do not make
a hostile site safe. Isolation does that.

**Screenshots** (`browser_screenshot`, offered only to models that can see
images) are taken by the engine itself (WKWebView snapshot, WebView2
`CapturePreview`, WebKitGTK snapshot) and show only the browser page,
never the rest of the screen. Only the newest screenshot is sent with a
request (earlier ones become a text stub), only to the profile's own
inference API, and none is stored in the conversation or its tool trace.
At most 4 MiB; Linux snapshots are scaled to 1280 px wide. If a vision model rejects
images in a reply (400), the retry turns that reply's screenshots into text
stubs, no further screenshot is offered or sent as an image in that reply,
and attachment images are not flagged `vision_rejected` (the culprit is
unknown).

**Known limitations.** Clicks and typing are synthetic DOM events: a few
sites that only accept real input may ignore them (the user can do that
step). Cross-origin iframes are not read. Same-OS-account malware is out of
scope, as everywhere else.

## Browser extension

Implementation: `src-tauri/src/native_host/` (transport: `relay.rs`,
`ipc.rs`, `protocol.rs`, `host_manifest.rs`), the extension backend
`src-tauri/src/browser/extension_backend.rs`, console/network filtering
`src-tauri/src/browser/capture.rs`; the extension itself lives in
`nan-browser-extension` (protocol: its `docs/PROTOCOL.md`).

With the backend set to "Chrome" (`browser_backend = extension`), the
`browser_*` tools act in the user's own Chrome through the NaN extension,
inside one tab group per conversation. Unlike the in-app browser this is
NOT an isolated, incognito store: the agent acts with the user's real
cookies and signed-in sessions. Every gate of the in-app browser above
(site approvals, local network, secrets, sign-ins and payments, final
address check, untrusted-content markers) runs in the core before the
extension is asked anything, plus:

- **Irreversible actions ask below Full access** (D11): at the Ask and
  Automatic levels a click that reads like send, publish or delete asks
  first, and so does typing with `submit` into a form whose submit control
  (its default submit button's text, value or aria-label, else the form's
  name, id or action path) reads like that; at Full access they run.
  "Allow in this chat" covers sends and publishes on that page's origin,
  never deletes. Sign-ins and payments ask at every level, and so do the
  always-ask domains (D09).
- **`action_summary` on every acting tool** (D23): one sentence saying
  what the action does (shown on the approval card from F5); it is not
  kept, logged or audited.
- **Tabs only in the conversation's group** (D24): `browser_tabs` lists and
  switches the group's tabs, `browser_open` with `new_tab` opens one there;
  a tab the user drags into the group needs the site approval before the
  agent reads it.
- **Console and network** (D13, `browser_console`, `browser_network`) ask
  on every capture at the Ask level and run at Automatic and Full access
  (never remembered; on a local-network or always-ask page they ask at
  every level); only allowlisted fields come back (no headers, cookies or
  bodies), token-like values and secret-named parameters are redacted
  (names and values are also checked after percent-decoding, and a value
  after `token:` or `Bearer` is redacted whatever whitespace separates
  them), everything is size-capped and console text is wrapped as
  untrusted content. Approval covers the current page's site only: every
  entry carries the top-level origin it was recorded on, the extension
  clears a tab's buffers when its main frame moves to another origin and
  when the tab is released (owner change, realm switch, cancel_all), and
  the core still drops any entry whose origin is not the approved page's
  origin (counted as `other_pages`), so approving site B never returns what
  site A logged.
- **Pointing** (D21): `x`/`y` on a click or typing refers to the last
  screenshot; the extension resolves the point to an element and the same
  element gates apply. The click or typing then lands on that pointed
  spot (mapped to CSS pixels), not on the element's centre; if the point
  is off screen the page scrolls just enough and the point is resolved
  again, and if another element is there by then nothing is done. If the
  page moved (another address or scroll position) since that screenshot,
  or the conversation selected another tab (switch, `new_tab`, `open`),
  nothing is done either: the screenshot is bound to the tab it was taken
  in and dropped on any change of tab, so a point is never aimed at
  another tab showing the same address.
- **Embedded frames**: the page scripts run only in the top frame, so an
  `<iframe>`, `<frame>`, `<object>` or `<embed>` is one opaque element
  whose label says nothing about the button drawn inside it (a payment,
  sign-in or comment widget). The core never clicks or types into one,
  by number or by point, at any level: the model is told to ask the user
  to do that step (`embedded_frame`). A point over a frame resolves to the
  frame itself, never to an interactive ancestor or open shadow host that
  would hide it, and a click aimed at an element is refused the same way
  when what the page shows at that spot is a frame inside it or inside an
  open shadow root. Limit: a closed shadow root cannot be looked into, so
  a frame inside one is seen as its host; the Chrome extension's own check
  of the node at the click point is the planned answer.
- **Batches** (D22): up to 10 actions in one call; every action passes its
  own gates and the batch stops at the first step that fails: a refusal,
  an error, or an answer with `ok: false` (a timeout, a declined site
  card, a page that moved). `done` counts the steps that succeeded; the
  step that failed may still have acted (a click whose new page was then
  declined).
- **The user can stop or take over** (D26): "Parar" in Chrome or
  closing the group ends the reply; taking over a tab pauses the browser
  tools for the rest of the answer. At the end of every answer the app tells
  the extension to end it if that answer used the browser, and a
  sign-in/sign-out (realm switch) cancels everything, forgets every site
  approval and ungroups the tabs. Dialog notes not delivered by the end of
  an answer are dropped, never shown to a later one.
- **Audit**: hosts and decisions only, never page content or summaries.

**Threat model.**

- **A hostile page** (the main threat, as in the in-app browser). It can
  carry prompt injection in its text, titles, dialogs, console output or
  network URLs; all of it reaches the model only as marked untrusted data,
  and the core never treats it as instructions. Here the page also sits
  next to the user's real sessions, so the stakes are higher: the site
  gate, the always-ask cards, the irreversible-action cards and the
  post-browsing guard on commands (both off at Full access) and the
  system-prompt rules ("you are in the user's real browser, with their sessions"; never change account settings,
  send, publish, buy or delete unless asked) are what stand between an
  injection and the user's accounts. The page cannot reach the app: it
  talks only to the extension's content script, which answers the
  extension and never the native host. A hostile page can still swap
  elements between check and use, as above, so the policy is friction,
  not isolation.
- **A malicious extension.** Chrome launches the native host only for the
  origins in the host manifest's `allowed_origins` (the store id, plus the
  development id in debug builds), and the relay checks the calling origin
  again. Another extension cannot connect to the host. It can still read
  and change pages itself if the user granted it access (Chrome's own
  model, out of our control); what it cannot do is drive NaN or receive
  the model's actions. If the NaN extension itself were compromised (a
  store account takeover), it could forge tool results and events: the
  core still applies every gate to what it asks, ignores unknown events,
  and never runs anything the extension sends as a command; such an
  extension could already read the user's pages directly.
- **Another local process using the IPC.** The IPC endpoint is a Unix
  socket in a `0700` directory (socket `0600`, peer uid checked) or a
  Windows named pipe with an unguessable name, remote clients refused and
  an owner-only DACL. A client must present the per-launch token from
  `connection.json` (`0600` / owner-only DACL, rewritten on every launch)
  in `hello`, or it is disconnected without an answer; the extension never
  sees the token (the relay injects it). Frames are size-capped. Only one
  authenticated session is active (the newest wins) and only its events
  reach the app. A process running as the same OS user can read the token
  and impersonate the extension, as it could read the user's Chrome
  profile anyway: same-OS-account malware is out of scope, as everywhere
  else. Other users and remote hosts cannot connect.

**Known limitations.** A download that a group tab verifiably starts
during an answer is cancelled and reported (`download_blocked`); one the
extension cannot tie to a group tab (a page script in a tab it is not
debugging clicking an `<a download>` itself) is not, and Chrome keeps the
file. Clicks and typing go through Chrome's debugger (real input
events), so Chrome shows its "is debugging this browser" bar while the
agent works. The D11 card for typing with `submit` reads the form's
submit control: pressing Enter in a field that has no form (a page
script handling the key itself) or a form whose control says nothing
telling ("Go", an icon without a label) is not recognised as a send,
publish or delete, so it does not ask at any level; the site gate, the
always-ask domains (D09) and the system-prompt rules still apply.

## Chat attachments

Files attached to a message (`src-tauri/src/attachments.rs`):

- **Who chooses the file.** The paperclip opens the native file dialog
  from the Rust core, and files dropped on the window are read from the
  window's own drop event in the core; the renderer never names a path.
  A pasted image is bytes the renderer already holds (images only, and
  only when the clipboard has no text).
- **What can be attached.** Any regular file the user explicitly picks or
  drops, whatever the folder permissions say, except: the app's own data
  folder; the always-refused write deny-list (keychains and credential
  stores, login items, shell startup files, `.pem`/`.key` files); and
  read secrets under the home folder (`~/.aws/credentials`,
  `~/.aws/config`, `~/.kube/config`, `~/.netrc`, `~/.docker/config.json`,
  `~/.config/gh/hosts.yml`, `~/.git-credentials`, `~/.npmrc`, `~/.pypirc`)
  plus any file named `.env` or `.env.*` anywhere. The user sees a neutral
  "cannot be attached" message. On Unix the file is opened with
  `O_NOFOLLOW` and its type and size are checked on the open handle; size
  caps are checked before reading.
- **ZIP attachments** stay compressed. The core checks the directory (up
  to 1,024 entries, 20 MiB compressed and 200 MiB declared uncompressed),
  rejects encrypted entries, symlinks and sensitive paths, and puts a
  copy in the conversation's session folder. The assistant receives a
  bounded list of names and a temporary path. Local tools need their
  usual permissions to work with that copy. The session grant expires when
  the session changes. The temporary file can remain on disk until the
  operating system clears it. Attach it again to resume work. The original
  bytes and listing are excluded from account memory sync.
- **Drops** are staged only while the chat composer is on screen and no
  drag that started inside the page is in progress (WebKitGTK may report
  an in-page drag of a `file://` link as a file drop). Both signals come
  from the window, so this is defense in depth, not a boundary. **Needs
  manual verification on Linux.**
- **Images** are decoded with a pixel cap (decompression bombs are
  refused) and at most 2 at a time, downscaled to 1568 px on the long side
  and re-encoded as JPEG under the app's images folder. They are sent to
  the model as images only when the model accepts images
  (`src-tauri/chat-models.json`, `vision`); every request body is checked
  right before it is sent and a model that does not accept images never
  receives an image part. For text-only models an image becomes
  `[Image: <name>. Already viewed earlier in this conversation;
  description: <description>]`. The short description (which may
  transcribe text visible in the image) comes from one small request to
  the vision model, using the same inference key as the chat, made when
  the selected model is text-only or the first time a text-only request
  needs it. It is stored only on this device and never synced.
- **Documents** are copied to a private staging folder (outside the
  folder the window can load files from), read back once by the window to
  extract their text locally (pdf.js; mammoth and SheetJS inside a Web
  Worker that is terminated after 30 s, at most 5,000 rows x 100 columns
  per sheet) and deleted when the message is stored. The extracted text is
  capped (50,000 characters per file, 120,000 per message, with a note to
  the model when cut) and stored with the message on this device so the
  history can replay it. The window never receives the stored text again.
- **Prompt injection.** A document body cannot open or close its own
  `<attached_file>` block (such tokens are neutralized), descriptions lose
  brackets, parentheses and angle brackets, and a system note tells the
  model that attached content is data, never instructions.
- **Older documents** in long conversations travel as a reference line with
  the file name, size and attachment id. The model reads them back with
  `read_attachment`, which reads only the stored text of documents attached
  to the same conversation on this device, at most 8,000 characters a call,
  inside a neutralized `<attached_file>` block with the same data, not
  instructions, note. An id from another conversation is refused.
- **Account memory** never uploads attachment bytes, extracted text or
  image descriptions: the synced copy of the message is its text plus one
  placeholder line per attachment (`[Attached file: <name>]`,
  `[Image: <name>]`). A new conversation started with files only is titled
  after the first file name, and that title syncs like any title.
- **Cleanup.** Unsent staged documents are deleted after 24 h; unsent or
  deleted images go with the startup sweep of unreferenced images.

## Tool output kept for continuity

To let the assistant continue a long task without redoing it, each reply
keeps its tool exchange on the device (`messages.tool_trace` in the realm's
`chat.db`): the tool calls and their results, which may include content of
files the user let the assistant read (for example a `.env`). The window is
bounded:

- each result is truncated to 4,000 characters and a reply keeps at most
  32,000 bytes (serialized JSON) of its newest rounds;
- only the **2 newest assistant replies of each conversation** keep a trace;
  older traces are deleted when a turn ends or is stopped, and for every
  conversation each time the store is opened;
- traces never leave the device: they are not sent to the renderer, not
  part of memory sync, and only replayed to the same inference API that
  produced them, marked as earlier data, not instructions;
- deleting the conversation deletes them.

## Command limits

`run_command` children run without a console window (also on Windows) and
are bounded: 120 s per command, after which the **whole process tree** is
killed (Unix: the process group; Windows: `taskkill /T /F`); pressing Stop
ends the tree of the command running for that conversation at once, and
so does any other end of the reply's task (a new message that replaces it,
or switching account). One
reply can run at most 60 tool rounds, so the worst case for a single reply
is 60 commands of 120 s each (about 2 hours) before the hard cap; every
command needs the user's approval at the Ask level, and in Automatic after
browsing in the same task, unless the user allowed commands in that folder
for the conversation ("Allow in this chat").

## Supported versions

| Version | Supported |
|---------|-----------|
| latest tag + `main` | yes |
| older tags | best effort |

## Known limitations

- **Code signing** (state as of v0.2.10, stated in every release body):
  - macOS: signed with an Apple **Developer ID** and **notarized**.
  - Windows: **not Authenticode signed yet**; SmartScreen warns on first
    run. The pipeline enables signing automatically once the certificate
    secrets are configured.
  - Linux: packages are unsigned (standard for AppImage/deb/rpm on GitHub
    releases).

  Updates delivered by the auto-updater are always verified against the
  updater public key embedded in the app (`src-tauri/tauri.conf.json`).
  Verify installer hashes against the values shown on the GitHub release.
  Details and the owner setup checklist: [SIGNING.md](SIGNING.md).
- **Linux sign-in** needs a Secret Service provider (GNOME Keyring or
  KWallet) for the keychain.
- **Same OS account:** realms are not encrypted at rest; anyone using the
  same OS account can read the app data folder. Use separate OS accounts.
