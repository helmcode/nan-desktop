# Notify — in-app notifications (phases 0–1)

The desktop client of the notifications each platform sends to its users. NaN
and Helmcode serve the same routes and shapes; the app asks the platform of the
active profile, with that profile's session.

## What is in the app

| Surface | Where | Notes |
|---|---|---|
| Core commands | `src-tauri/src/notifications.rs` | `notify_unseen`, history, fetch one, `notify_seen`, clicks. NaN and Helmcode profiles; any other is refused before the token is read. Only the active, bound profile is served (`realm::dir_for_in`), so naming the other linked profile answers `unavailable` and reads nothing. The session JWT stays in the core; the renderer only gets data or a fixed `{code}`. Replies are capped at 256 KB, redirects are off. |
| Images | `<app data>/images/notify` | Downloaded only from the profile's own host (`assets.nan.builders` or `assets.helmcode.com`), under `/notify/`, no credentials, no redirects, https only. 600 KB cap (also for streamed replies), content type and magic bytes checked (`image_edit::sniff_format`), re-checked on every cache hit. File name is `sha256(url)`. Each host is a deploy precondition of its platform (see Deploy). |
| Modal | `src/notify/NotifyModal.tsx` | `single` / `featured` / `flat`. A `critical` is an `alertdialog` with no ✕, no Esc and no outside click, only «Entendido»; any non-dismissible notification gets «Entendido». Bodies are sanitized markdown, never raw HTML. A CTA that opens the system browser says so in visible copy (en and es), not only with its icon. |
| Session cycle | `src/notify/NotifyHost.tsx` | Once per account and session, criticals first; `seen` on close. At most 3 criticals per cycle (`MAX_CRITICALS`), and a repeated id ends it, so a platform that keeps answering cannot trap the user. The guard is cleared on sign-out and on boot without a session. |
| History | bell next to the account chip | Paginated, unseen dot on the bell, reopens a notification; a gone one is dropped in place. |

## Deploy

- No VERSION file in this repo: the notify code ships with the next desktop
  release.
- **Release order per platform (a precondition).** One desktop binary serves
  both profiles, and a profile whose half is missing stays quiet
  (`unavailable`, no bell, no modal). The order to keep is:

  1. **API module, `app` channel.** The platform serves
     `/api/notifications/*` AND accepts the desktop session on the `app`
     channel. While the module is off every endpoint answers 404; while only
     the web channel exists the desktop session gets 403
     `channel_unavailable`. In both cases the app shows nothing for that
     profile. A 401 without a session proves neither: check that a real
     desktop session gets 200 from `/api/notifications/unseen`.
  2. **Image host.** The profile's host exists and serves
     `/notify/<sha256>.webp`: DNS record, bucket, and the platform's
     `NOTIFY_ASSETS_PUBLIC_BASE_URL` pointing at it. The host is a constant
     in `src-tauri/src/notifications.rs` (`assets_host`); change it there
     before the release if it moves. Until the bucket serves that path every
     image of the profile is dropped silently (`image: null`, fail closed),
     including the `featured` layout.
  3. **Desktop release.**

- Helmcode accepts the desktop session from helmcode/enterprise-api#215 on.
  Deploy that version, with its migrations (103 and 104, see that
  repository's docs/NOTIFY.md), before the desktop release.
- The bucket and `NOTIFY_ASSETS_PUBLIC_BASE_URL` live in each platform's
  infra, not in this repo.
- The modal shows the existing BrandMark: the repo has no NaN logo asset yet.

## Known follow-ups

- The `images/notify` cache is never pruned (bounded by published
  notifications).
- History row ids are validated only when a row is reopened.
