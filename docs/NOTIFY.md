# Notify — in-app notifications (phases 0–1)

The desktop client of the notifications each platform sends to its users. NaN
and Helmcode serve the same routes and shapes; the app asks the platform of the
active profile, with that profile's session.

## What is in the app

| Surface | Where | Notes |
|---|---|---|
| Core commands | `src-tauri/src/notifications.rs` | `notify_unseen`, history, fetch one, `notify_seen`, clicks. NaN and Helmcode profiles; any other is refused before the token is read. The session JWT stays in the core; the renderer only gets data or a fixed `{code}`. Replies are capped at 256 KB, redirects are off. |
| Images | `<app data>/images/notify` | Downloaded only from the profile's own host (`assets.nan.builders` or `assets.helmcode.com`), under `/notify/`, no credentials, no redirects, https only. 600 KB cap (also for streamed replies), content type and magic bytes checked (`image_edit::sniff_format`), re-checked on every cache hit. File name is `sha256(url)`. |
| Modal | `src/notify/NotifyModal.tsx` | `single` / `featured` / `flat`. A `critical` is an `alertdialog` with no ✕, no Esc and no outside click, only «Entendido»; any non-dismissible notification gets «Entendido». Bodies are sanitized markdown, never raw HTML. |
| Session cycle | `src/notify/NotifyHost.tsx` | Once per account and session, criticals first; `seen` on close. The guard is cleared on sign-out and on boot without a session. |
| History | bell next to the account chip | Paginated, unseen dot on the bell, reopens a notification; a gone one is dropped in place. |

## Deploy

- No VERSION file in this repo: the notify code ships with the next desktop
  release.
- While a platform's API has the module off, every notify endpoint answers 404
  and the app shows nothing for that profile.
- Each profile's image host is a constant in `notifications.rs`
  (`assets_host`). If one moves, change it before the release; otherwise every
  image of that profile is dropped (fail closed).
- The modal shows the existing BrandMark: the repo has no NaN logo asset yet.

## Known follow-ups

- The `images/notify` cache is never pruned (bounded by published
  notifications).
- History row ids are validated only when a row is reopened.
