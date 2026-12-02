// Public community links shown in Settings > Account (R22). Opened in the
// system browser through the core's open_external command (https-only).

export const REPOSITORY_URL = "https://github.com/helmcode/nan-desktop";
export const REPORT_ISSUE_URL = `${REPOSITORY_URL}/issues/new`;

// Settings > Browser (F5): the NaN Chrome extension's own Web Store listing.
// Its id is the one the native host allows (STORE_EXTENSION_ID in
// src-tauri/src/native_host/mod.rs); communityLinks.test.ts fails if they
// drift apart.
export const EXTENSION_STORE_URL = "https://chromewebstore.google.com/detail/hlekhjngblhcickdlaafkmmjjnljehde";
