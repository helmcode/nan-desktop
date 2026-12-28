# How memory and your data work

> What the app stores, where, and what (if anything) leaves your device.
> Credential storage and per-user realms are specified in
> [SECURITY.md](../SECURITY.md).

**Principle: the working copy is always local.** The chat reads and writes a
SQLite database on your device (`chat.db`, inside your account's realm
folder, `<app data>/realms/<id>/`). The cloud is a *sync*, never a
dependency: if it is unreachable, everything keeps working.

**One realm per account.** Each signed-in account gets its own folder on the
device (conversations, skills, team skills cache, folder grants, memory
settings). Another account on the same computer, even on the same platform,
sees none of it; signing out keeps it for when you sign back in.

## Cloud sync (default)

- Every conversation is stored in **your account** through the platform's
  memory API — `api.nan.builders` (NaN) or `api.helmcode.com` (Helmcode) —
  authenticated with your login session. Your inference key never travels
  there; it never leaves the Rust core.
- Sync is **incremental**: the account listing is read page by page (100
  conversations at a time, following the server's `next_cursor`), and the
  position reached is kept next to the conversations themselves, inside
  `chat.db`, so later syncs ask only for what changed. That position never
  moves past a conversation left for next time (a reply was still being
  written, or a page could not be written), and it is forgotten with the
  database: a deleted or replaced `chat.db` is read from the beginning
  again. The merge is idempotent and the newest copy of a conversation
  wins.
- **Deleting a conversation deletes it everywhere.** If you delete it on one
  device, your other devices delete their copy on their next sync, also if
  it is the chat open on screen: the account never brings a deleted
  conversation back, whatever its timestamp. Uploads say they understand
  deletions, so a conversation deleted on any device is never stored back,
  and a deletion goes out even while an upload is failing. On your other
  devices, the only things lost are what existed only there: messages they
  sent that had not been uploaded yet, and images that existed only there
  (images are never uploaded). What you never sent is not lost: text typed
  and not sent, messages still waiting to be sent and their files, the
  text and files of a message edit you left open (only what you changed;
  the message's own attachments stay with it) and the composer's images an
  open image edit borrowed move to a new chat, and a notice says so. A
  document either box was still reading is read again there; images you
  picked for an image edit are not attachments, so only their originals
  stay on disk. A conversation with a reply or an image still being
  written is deleted when that work ends, not in the middle of it, and a
  reply cut off by closing the app is closed when you open it again with a
  notice that says it was interrupted and a button to continue it. A
  conversation that was never uploaded, or one of another account, is never
  deleted this way. The 200-conversation limit removes the oldest
  conversations from the account: that is not a deletion, and nothing is
  deleted here because a conversation is missing from a listing. The
  account keeps at most 2000 deletion records per user (the oldest are
  dropped) and they disappear with your account; they hold only the
  conversation id and timestamps, never a title or content.
- **Multi-device by design**: same account, same conversations on every
  machine you sign in from.
- **Abuse limits**: 2 MiB per message, 50 MiB per user, 200 conversations
  (the oldest are evicted). Uploads leave in batches of at most 1.9 MiB and
  200 conversations; a conversation too large to fit in a request of its
  own stays on this device and is retried later. Reads and writes are rate
  limited by the platform: a busy service pauses this cycle, also when it
  answers 503 with Retry-After, and the rest goes up next time; it never
  turns the account memory off.
- **Strict isolation**: every row carries your `user_id` (plus `org_id` on
  Helmcode enterprise) — no user can ever read or write another user's
  memory.

## Local-only mode (optional, in Settings)

- Nothing ever leaves your device.
- Switching modes performs a one-time migration in the direction of the
  change (local → cloud uploads, cloud → local downloads), safe to
  interrupt.
- You can switch back at any time without duplicates.
- Going back to cloud sync takes the account as it is: a conversation
  deleted there meanwhile is deleted here too, even if this device worked
  on it for months while local-only.

## Silent degradation

If the platform is unreachable (timeout, maintenance, memory API absent),
the app keeps working 100% locally and reconciles on the next cycle. The
chat never blocks and you are never signed out because of it.

## What NEVER leaves your device

- **Images** you generate or view (local files, never synced). The one
  exception is an image you explicitly send to **Edit**: its bytes go to the
  platform's edit endpoint for that request only (see below).
- **Credentials** (the encrypted local vault, see SECURITY.md).
- **Your prompts and responses**: the platform keeps a strict zero-logs
  policy — no prompt or response content is recorded anywhere.
- **Files you share as artifacts** are uploaded only when you press
  **Share** and confirm the recipients (see the README); "Shared links"
  lets you revoke them.
- **Your skills** (`<realm>/plugins/`), unless you explicitly press
  **Share with my team** on one (Helmcode organizations with sharing on).
  Only that skill's bundle (`SKILL.md` + its reference files) is uploaded,
  after a confirmation that shows exactly what teammates will see.

## Skills shared by your team (Helmcode)

- The team library is not synced like conversations: it is a read-only
  cache of what the org approved. `<realm>/skills-cache/<profile>/`
  holds `index.json` (the last list, its ETag, which bundles are cached
  and which local skills you shared) and one `<id>/<sha>.json` per cached
  bundle, written atomically.
- Refreshed on startup, when the Plugins view opens and every 15 minutes,
  with `If-None-Match` (a 304 changes nothing). Approved bundles are
  downloaded so **Use** works offline.
- **Revocation is effective**: a skill no longer listed as approved
  (rejected, hidden, deleted, or you left the org) is deleted from the
  cache on the next successful list, and the core refuses to cache or use
  a bundle that is not currently listed as approved. If the org turns
  sharing off (404), the whole cache is cleared. Offline, the last copy
  keeps working.
- Cached bundles are re-validated (same rules as a local save) and checked
  against their content hash on every read; a tampered file is ignored.
- **Duplicate in my skills** makes an independent local copy: it is never
  linked back or updated by the team version.

## At rest on your machine

- `chat.db` is plain SQLite, protected by OS user separation and disk
  encryption (FileVault/BitLocker) — the same tradeoff ChatGPT, Claude and
  other desktop assistants make.
- Credentials are stronger: AES-256-GCM in an encrypted vault whose master
  key lives in the OS keychain (release builds) — see SECURITY.md.

## Image edits (lineage)

Editing an image happens in the chat (both profiles, desktop sessions
only): "Edit" in a chat image's menu (generated, edited or attached), or
"Edit images" in the composer, opens the edit mode above the composer, and
the composer text is the instruction. An edit sends 1 to 5 selected images
(the base plus up to 4 references) and your instruction to the profile's
platform API (`POST /v1/images/edits` on NaN, `POST /v1/desktop/images/edits` on
Helmcode; each image at most 20 MB, checked when a file is picked and again
before sending; a copy larger than the image service takes, 3.5 MB, is
scaled down and re-encoded in memory just for the upload, the original
file is never changed), authenticated with your desktop login session (never the
inference key). The Rust core reads the image bytes from disk itself; only
this app's own images are accepted: chat images under `<app data>/images`,
images you attached to a sent message (`<app data>/images/attachments`),
and staged copies of your own files. Files you choose with the native
multi-select dialog (opened by the core) or drop on the chat window while
editing can come from ANY folder: the path comes from the operating system,
never from the app's web view, so no working-folder grant is needed and
none is widened. A file the chat or the preview pane shows from a working
folder is staged only through that folder's grant. Whatever the source, a
file is never taken from the app data folder or from credential,
login-item, shell-startup, key-file or `.env`-style locations; the checked
bytes are copied to `<app data>/images/staged` and kept there so the next
iterations can reuse them (the copies are removed at startup once they are
older than 24 h).
Image chips already in the composer (attached or pasted) join the edit as
references: their prepared copies under `<app data>/images/attachments`
are used as they are, nothing is copied again. A pick or a drop stages at
most as many files as the edit still takes, so nothing is copied only to be
thrown away.
The edit mode keeps its images and marks in memory only while it is open;
nothing about it is persisted beyond the chat rows each edit creates.
Leaving it (Esc, the X on the "Editing" chip, or another chat) deletes
nothing on disk or in `chat.db`. Likewise
"Remove from preview" only makes the preview pane forget the image; the
file and its chat row are untouched. Region marks (brush strokes,
rectangles; Undo or Cmd/Ctrl+Z removes the last one) stay
on an overlay in memory and are never drawn into your image. An edit with
marks paints them onto a copy of the base (PNG at most 2048 px on its
long side, written by the core to
`<app data>/images/annotations`), sends that copy as the second image right
after the untouched base, and adds a fixed sentence to the instruction
("only change the area marked in magenta in the second image"); the stored
chat row carries that full instruction. The marked copy is deleted as soon
as its edit ends (done, error or cancel), never shows in the chat, and a
copy left by a crash is removed by the same 24 h startup sweep as the
staged files. The marked copy rides in one extra slot, so a request
carries at most 6 images (5 of yours plus the marked copy). The region
tools need an edit model that takes at least two images per request (both
profiles' `gemini-nano-banana-2.1` takes six); on a one-image model they
are shown as unavailable. The result comes back
inline (`b64_json`), is saved locally like a generated image and stored in
`chat.db` as a new assistant row whose `parent_message_id` points at the
message the source image came from; the chat shows it with an "Edited"
badge and a link to the original. Image rows stay device-local: like every
image, edits are never part of the cloud sync. The instruction text and
image bytes are never logged.

## Chat model picker (allowlist)

The model picker is allowlist-driven, not a blocklist. `src-tauri/chat-models.json`
lists the exact `/v1/models` ids to show (`models`, in display order, each with
its `intelligence` rank on the slider and its `vision` default) and the
`headliner` that is always first and is the default model. Everything else
about a model (display name, mode, context window, output limit, `supports_*`
flags) comes from the `/v1/models` response itself, read by `models_list`
into the catalog in `src-tauri/src/models/`. Ids the server
serves but the file does not list never appear; listed ids the server does not
serve are omitted. To change the picker, edit only that file (keep `headliner`
equal to `DEFAULT_MODEL` in `src-tauri/src/chat.rs` and `src/App.tsx` — a unit
test pins it). The file is embedded at compile time; a malformed file falls
back to the default model alone (`deepseek-v4-flash`).
