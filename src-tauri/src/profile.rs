//! Profile store (T3b, S2/S12): the app talks to exactly two owned tenants.
//!
//! `profiles.json` (schema v3) in the app data dir persists the canonical
//! profile list next to the active profile id and, per profile, the user
//! currently bound to it (the privacy fix: see `realm.rs`). The profile definitions are
//! compiled-in constants: there is deliberately no API to add, edit or
//! remove profiles and no user-configurable endpoint anywhere, so the binary
//! cannot be pointed at anything but the two owned tenants (S2/S12).
//!
//! Any pre-existing v1/v2 document (custom profiles, `base_url` fields, no
//! bindings) is migrated on load: rewritten to v3 with custom profiles
//! dropped and the active id kept only when it is one of the two known ids.
//! A v2 document carries no binding, so every profile starts unbound: the
//! first login after the update binds that user (see `realm.rs`).
//!
//! Secrets never live in this file (S4): the inference API key is stored in
//! the encrypted credential vault (`credentials.rs`) with account = the
//! user's realm key (`<profile-id>:<user-id>`), and the login session JWT
//! under account = `<realm-key>.session`. The binding (user id, email and
//! realm hash) is NOT a secret and must live outside the vault: a vault
//! reset (round 13 signature stamp) signs the user out but must never make
//! the app forget whose local data is whose.
//!
//! Everything here is pure logic (seed / parse / migrate / validate / mutate)
//! or path-injected file I/O, free of Tauri types, so it can be unit-tested
//! against a temp dir. Tauri glue (resolving the app data dir, credential
//! access) lives in `lib.rs` / `device_flow.rs` / `credentials.rs`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Keychain service of the app (S4). Since round 5 it holds a single item,
/// the vault master key (release builds); before round 5 it held one item per
/// secret (account = profile id for the inference key, `<profile-id>.session`
/// for the session JWT), which `credentials.rs` migrates into the vault.
pub const KEYRING_SERVICE: &str = "com.helmcode.nan.desktop";

/// Config file name inside the app data dir.
pub const STORE_FILE: &str = "profiles.json";

/// Current on-disk schema version. A file without this exact version is
/// migrated (rewritten) on load. v3 adds the per-profile user bindings.
pub const STORE_VERSION: u32 = 3;

// ---------------------------------------------------------------------------
// The two locked profiles (S2). Constants on purpose: no code path can widen
// this set, and no base URL ever crosses the IPC boundary to the renderer.
// ---------------------------------------------------------------------------

pub const NAN_ID: &str = "nan";
pub const NAN_NAME: &str = "NaN community";
/// Device-flow + account platform for the NaN community (hosts
/// `/api/auth/device/*`).
pub const NAN_PLATFORM_BASE: &str = "https://cloud-api.nan.builders";
/// OpenAI-compatible inference root for the NaN community (hosts
/// `/v1/chat/completions`, …).
pub const NAN_INFERENCE_BASE: &str = "https://api.nan.builders/v1";

pub const HELMCODE_ID: &str = "helmcode";
pub const HELMCODE_NAME: &str = "Helmcode enterprise";
/// Device-flow + account platform for Helmcode enterprise (hosts
/// `/api/auth/device/*`).
pub const HELMCODE_PLATFORM_BASE: &str = "https://cloud-api.helmcode.com";
/// OpenAI-compatible inference root for Helmcode enterprise.
pub const HELMCODE_INFERENCE_BASE: &str = "https://api.helmcode.com/v1";

/// One inference tenant: where sign-in happens and where inference calls go.
/// Both URLs are compiled-in; the renderer never receives them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub platform_base: String,
    pub inference_base: String,
}

/// The exactly-two locked profiles, in display order (S2).
pub fn canonical_profiles() -> Vec<Profile> {
    vec![
        Profile {
            id: NAN_ID.to_string(),
            name: NAN_NAME.to_string(),
            platform_base: NAN_PLATFORM_BASE.to_string(),
            inference_base: NAN_INFERENCE_BASE.to_string(),
        },
        Profile {
            id: HELMCODE_ID.to_string(),
            name: HELMCODE_NAME.to_string(),
            platform_base: HELMCODE_PLATFORM_BASE.to_string(),
            inference_base: HELMCODE_INFERENCE_BASE.to_string(),
        },
    ]
}

/// Look up a locked profile by id.
pub fn profile_by_id(id: &str) -> Option<Profile> {
    canonical_profiles().into_iter().find(|p| p.id == id)
}

/// The platform base (device-flow endpoints) of a locked profile.
pub fn platform_base_for(id: &str) -> Option<&'static str> {
    match id {
        NAN_ID => Some(NAN_PLATFORM_BASE),
        HELMCODE_ID => Some(HELMCODE_PLATFORM_BASE),
        _ => None,
    }
}

/// The inference base (chat/images/audio) of a locked profile.
pub fn inference_base_for(id: &str) -> Option<&'static str> {
    match id {
        NAN_ID => Some(NAN_INFERENCE_BASE),
        HELMCODE_ID => Some(HELMCODE_INFERENCE_BASE),
        _ => None,
    }
}

/// Desktop-only image GENERATION route, the same path on both tenants'
/// platform APIs (the server forces the model, `n=1`).
pub const DESKTOP_GENERATIONS_PATH: &str = "/v1/desktop/images/generations";

/// Image EDIT route of a locked profile's platform API. The tenants mount it
/// on different paths: the community serves the public-shaped
/// `/v1/images/edits` (desktop sessions only), the enterprise platform the
/// desktop twin `/v1/desktop/images/edits`.
pub fn image_edits_path(id: &str) -> Option<&'static str> {
    match id {
        NAN_ID => Some("/v1/images/edits"),
        HELMCODE_ID => Some("/v1/desktop/images/edits"),
        _ => None,
    }
}

/// The bridge model both tenants' DESKTOP image routes run, generation and
/// edits alike (cloud-api and enterprise-api `DesktopImageModelName`). The
/// server forces it; the app never sends `model` and only stores this id on
/// the result rows.
pub const DESKTOP_IMAGE_MODEL: &str = "gemini-nano-banana-2.1";

/// The model each tenant's edit route runs (the server picks it; the app
/// never sends `model`). Mirrored by `editModelFor` in `src/studio/studio.ts`
/// so the Studio tray offers exactly as many images as the model accepts.
pub fn image_edit_model(id: &str) -> Option<&'static str> {
    match id {
        NAN_ID | HELMCODE_ID => Some(DESKTOP_IMAGE_MODEL),
        _ => None,
    }
}

/// Largest source image (bytes on disk, i.e. decoded) each tenant's edit
/// route accepts: the community keeps the desktop's 20 MiB (its server takes
/// up to 25 MB per part), the enterprise platform refuses anything over
/// 10 MiB (`MaxEditImageBytes`). Mirrored by `maxEditImageBytes` in
/// `src/studio/studio.ts` for the error copy.
pub fn image_edit_max_bytes(id: &str) -> Option<u64> {
    match id {
        NAN_ID => Some(20 << 20),
        HELMCODE_ID => Some(10 << 20),
        _ => None,
    }
}

/// Whether `id` is one of the two locked profile ids.
pub fn is_known_profile_id(id: &str) -> bool {
    id == NAN_ID || id == HELMCODE_ID
}

// ---------------------------------------------------------------------------
// Store document
// ---------------------------------------------------------------------------

/// The account currently bound to a platform profile on this device: the
/// user whose local data realm is in use (see `realm.rs`). Not a secret (the
/// renderer shows the email in the identity chip) and never a credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundUser {
    /// The account id the platform reported at login (`/api/auth/me`).
    pub id: String,
    /// The account email, when the platform reported one (display only).
    #[serde(default)]
    pub email: Option<String>,
    /// `realm::realm_hash(realm::realm_key(profile, id))`: the folder name of
    /// this user's data realm. Stored for display/debug and re-verified on
    /// every load (a mismatch drops the binding, never redirects data).
    pub realm: String,
}

impl BoundUser {
    /// Bind `id` (and `email`) for `profile_id`, deriving the realm hash.
    pub fn new(profile_id: &str, id: &str, email: Option<String>) -> Self {
        BoundUser {
            id: id.to_string(),
            email,
            realm: crate::realm::realm_hash(&crate::realm::realm_key(profile_id, id)),
        }
    }

    /// The realm key (`<profile-id>:<user-id>`) of this binding.
    pub fn realm_key(&self, profile_id: &str) -> String {
        crate::realm::realm_key(profile_id, &self.id)
    }

    /// Whether this binding is well formed for `profile_id`: a valid user id
    /// and a realm hash that matches it. A tampered `realm` never points the
    /// app at another user's folder: the binding is simply dropped.
    pub fn is_valid_for(&self, profile_id: &str) -> bool {
        crate::realm::valid_user_id(&self.id)
            && self.email.as_deref().is_none_or(crate::realm::valid_email)
            && self.realm == crate::realm::realm_hash(&self.realm_key(profile_id))
    }
}

/// The on-disk store (`profiles.json` document, schema v3). The profile list
/// is always the canonical one; `active_profile` and `bindings` are the real
/// user state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileStore {
    pub version: u32,
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub active_profile: Option<String>,
    /// Profile id -> the user currently bound to it on this device. Kept on
    /// sign-out (the realm data stays, nothing is deleted); replaced only by
    /// an explicit, successful login of another user.
    #[serde(default)]
    pub bindings: BTreeMap<String, BoundUser>,
    /// Set when this document was migrated from a pre-v3 (pre-realm) one:
    /// the app was updated and nobody has signed in since, so the login
    /// screen says that everyone signs in one more time. Cleared by the first
    /// successful [`ProfileStore::bind`]. A fresh install never sets it.
    #[serde(default)]
    pub relogin_pending: bool,
}

/// The store seeded on first run: the locked profiles, nothing active, no
/// bound user (S2).
pub fn default_store() -> ProfileStore {
    ProfileStore {
        version: STORE_VERSION,
        profiles: canonical_profiles(),
        active_profile: None,
        bindings: BTreeMap::new(),
        relogin_pending: false,
    }
}

/// Whether every binding is keyed by a known profile and well formed.
fn bindings_valid(bindings: &BTreeMap<String, BoundUser>) -> bool {
    bindings
        .iter()
        .all(|(profile_id, user)| is_known_profile_id(profile_id) && user.is_valid_for(profile_id))
}

/// Parse a stored document. `None` means "treat as stale/corrupt": not valid
/// JSON, not schema v3, a profile list that is not exactly the canonical one,
/// an active id that is not one of the two known ids, or a malformed
/// binding.
pub fn parse_store(raw: &str) -> Option<ProfileStore> {
    let store: ProfileStore = serde_json::from_str(raw).ok()?;
    let locked = store.version == STORE_VERSION
        && store.profiles == canonical_profiles()
        && store
            .active_profile
            .as_ref()
            .is_none_or(|id| is_known_profile_id(id))
        && bindings_valid(&store.bindings);
    locked.then_some(store)
}

/// Migrate any previously stored document (v1 with custom profiles, a v2
/// without bindings, a hand-tampered v3, or corrupt JSON) to the locked v3
/// store. The active id survives only when it is one of the two known ids;
/// a binding survives only when it is well formed for a known profile
/// (a v2 document has none, so every profile starts unbound); everything
/// else (custom profiles, user-configured URLs) is dropped (S2/S12).
pub fn migrate_store(raw: &str) -> ProfileStore {
    let value: serde_json::Value = serde_json::from_str(raw).unwrap_or(serde_json::Value::Null);
    let active = value
        .get("active_profile")
        .and_then(|v| v.as_str())
        .filter(|id| is_known_profile_id(id))
        .map(str::to_string);
    let bindings = value
        .get("bindings")
        .and_then(|v| v.as_object())
        .map(|map| {
            map.iter()
                .filter_map(|(profile_id, raw)| {
                    let user: BoundUser = serde_json::from_value(raw.clone()).ok()?;
                    (is_known_profile_id(profile_id) && user.is_valid_for(profile_id))
                        .then(|| (profile_id.clone(), user))
                })
                .collect()
        })
        .unwrap_or_default();
    // A real pre-v3 document (v1 has no version, v2 has no bindings) means
    // the app was just updated: the one-time re-login notice is due. A
    // tampered v3 document keeps whatever it said; corrupt JSON (not an
    // object) is not evidence of an update.
    let pre_v3 = value.is_object()
        && value
            .get("version")
            .and_then(|v| v.as_u64())
            .is_none_or(|v| v < u64::from(STORE_VERSION));
    let relogin_pending = pre_v3
        || value
            .get("relogin_pending")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    ProfileStore {
        active_profile: active,
        bindings,
        relogin_pending,
        ..default_store()
    }
}

/// Load the store from `dir`, creating or migrating `profiles.json` as
/// needed: a missing file is seeded with [`default_store`]; a file that is
/// not a valid locked v3 document is migrated (rewritten) on load. Only real
/// I/O failures are returned as `Err`.
pub fn load_or_seed(dir: &Path) -> Result<ProfileStore, String> {
    let path = dir.join(STORE_FILE);
    match std::fs::read_to_string(&path) {
        Ok(raw) => {
            if let Some(store) = parse_store(&raw) {
                return Ok(store);
            }
            // Missing version (v1), a v2 document, tampered fields, custom
            // profiles, an unknown active id or corrupt JSON: rewrite the
            // locked v3 document, keeping a valid active id and valid
            // bindings when present.
            let store = migrate_store(&raw);
            save(dir, &store)?;
            Ok(store)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let store = default_store();
            save(dir, &store)?;
            Ok(store)
        }
        Err(err) => Err(err.to_string()),
    }
}

/// Persist `store` as pretty JSON under `dir`/`profiles.json`.
pub fn save(dir: &Path, store: &ProfileStore) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let json = serde_json::to_string_pretty(store).map_err(|err| err.to_string())?;
    std::fs::write(dir.join(STORE_FILE), json).map_err(|err| err.to_string())
}

/// Vault account for a realm's inference API key: the realm key itself
/// (`<profile-id>:<user-id>`), so two users of one tenant never share a key
/// slot.
pub fn key_account(realm_key: &str) -> String {
    realm_key.to_string()
}

/// Vault account for a realm's login session JWT (`<realm-key>.session`).
pub fn session_account(realm_key: &str) -> String {
    format!("{realm_key}.session")
}

/// Pre-realm (v0.2.6 and older) vault and keychain account of a profile's
/// inference key: the bare profile id. Never read as a credential any more
/// (it does not say WHICH user it belongs to); only deleted, and probed by
/// the pre-round-5 keychain migration.
pub fn legacy_key_account(profile_id: &str) -> String {
    profile_id.to_string()
}

/// Pre-realm account of a profile's session JWT (`<profile-id>.session`).
pub fn legacy_session_account(profile_id: &str) -> String {
    format!("{profile_id}.session")
}

/// Mask a key for display: at most its last 4 characters. Keys of 4
/// characters or fewer are masked entirely so the mask never reveals the
/// whole secret.
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() > 4 {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("••••{tail}")
    } else {
        "••••".to_string()
    }
}

impl ProfileStore {
    /// Mark the profile `id` active. Fails for unknown ids without touching
    /// the current value (only the two locked ids are ever valid, S2).
    pub fn set_active_profile(&mut self, id: &str) -> Result<(), String> {
        if !self.profiles.iter().any(|p| p.id == id) {
            return Err(format!("unknown profile id: {id:?}"));
        }
        self.active_profile = Some(id.to_string());
        Ok(())
    }

    /// Clear the active profile (sign-out). The binding is kept on purpose:
    /// the realm data stays on disk and the same user gets it back on their
    /// next login.
    pub fn clear_active_profile(&mut self) {
        self.active_profile = None;
    }

    /// The user bound to `profile_id`, if any.
    pub fn binding(&self, profile_id: &str) -> Option<&BoundUser> {
        self.bindings.get(profile_id)
    }

    /// The active profile id together with its bound user. `None` when no
    /// profile is active or the active profile has no bound user (both mean
    /// "signed out": no realm is readable).
    pub fn active_binding(&self) -> Option<(&str, &BoundUser)> {
        let id = self.active_profile.as_deref()?;
        Some((id, self.bindings.get(id)?))
    }

    /// Bind `user` to `profile_id` (replacing any previous binding). Fails
    /// for unknown profile ids or a malformed user without mutating.
    pub fn bind(&mut self, profile_id: &str, user: BoundUser) -> Result<(), String> {
        if !is_known_profile_id(profile_id) {
            return Err(format!("unknown profile id: {profile_id:?}"));
        }
        if !user.is_valid_for(profile_id) {
            return Err("malformed user binding".to_string());
        }
        self.bindings.insert(profile_id.to_string(), user);
        // The first sign-in after the update has happened.
        self.relogin_pending = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn read_store(dir: &TempDir) -> String {
        std::fs::read_to_string(dir.path().join(STORE_FILE)).expect("store file readable")
    }

    #[test]
    fn constants_match_the_locked_spec() {
        // S2: the two tenants and their exact base URLs, platform without
        // /v1, inference with /v1. Nothing else may ever appear.
        assert_eq!(
            platform_base_for("nan"),
            Some("https://cloud-api.nan.builders")
        );
        assert_eq!(
            inference_base_for("nan"),
            Some("https://api.nan.builders/v1")
        );
        assert_eq!(
            platform_base_for("helmcode"),
            Some("https://cloud-api.helmcode.com")
        );
        assert_eq!(
            inference_base_for("helmcode"),
            Some("https://api.helmcode.com/v1")
        );
        assert_eq!(platform_base_for("anything-else"), None);
        assert_eq!(inference_base_for("anything-else"), None);
        let profiles = canonical_profiles();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].id, "nan");
        assert_eq!(profiles[0].name, "NaN community");
        assert_eq!(profiles[1].id, "helmcode");
        assert_eq!(profiles[1].name, "Helmcode enterprise");
    }

    #[test]
    fn image_routes_and_edit_models_are_per_profile() {
        assert_eq!(DESKTOP_GENERATIONS_PATH, "/v1/desktop/images/generations");
        assert_eq!(image_edits_path("nan"), Some("/v1/images/edits"));
        assert_eq!(
            image_edits_path("helmcode"),
            Some("/v1/desktop/images/edits")
        );
        assert_eq!(image_edits_path("anything-else"), None);
        // Both platforms force the same bridge model on their desktop image
        // routes (cloud-api / enterprise-api `DesktopImageModelName`).
        assert_eq!(DESKTOP_IMAGE_MODEL, "gemini-nano-banana-2.1");
        assert_eq!(image_edit_model("nan"), Some("gemini-nano-banana-2.1"));
        assert_eq!(image_edit_model("helmcode"), Some("gemini-nano-banana-2.1"));
        assert_eq!(image_edit_model("anything-else"), None);
    }

    #[test]
    fn edit_image_size_caps_follow_each_platform() {
        // cloud-api: 25 MB per part (the desktop keeps its own 20 MiB);
        // enterprise-api: `MaxEditImageBytes = 10 << 20` decoded.
        assert_eq!(image_edit_max_bytes("nan"), Some(20 << 20));
        assert_eq!(image_edit_max_bytes("helmcode"), Some(10 << 20));
        assert_eq!(image_edit_max_bytes("anything-else"), None);
    }

    #[test]
    fn seeds_locked_v2_store_on_first_run() {
        let dir = TempDir::new().expect("temp dir");

        let store = load_or_seed(dir.path()).expect("seed");

        assert_eq!(store.version, STORE_VERSION);
        assert_eq!(store.profiles, canonical_profiles());
        assert_eq!(store.active_profile, None);

        // The seeded file must be on disk and re-parse to the same store.
        let reread = parse_store(&read_store(&dir)).expect("seeded file parses");
        assert_eq!(reread, store);
    }

    #[test]
    fn v1_store_with_custom_profiles_migrates_and_drops_them() {
        let dir = TempDir::new().expect("temp dir");
        // A T3-era v1 document: custom profile with a user-supplied URL, and
        // that custom profile active.
        let v1 = r#"{"profiles":[{"id":"nan","name":"NaN community","base_url":"https://api.nan.builders/v1"},{"id":"helmcode","name":"Helmcode enterprise","base_url":"https://api.helmcode.com/v1"},{"id":"my-lab","name":"My Lab","base_url":"http://127.0.0.1:9999/v1"}],"active_profile":"my-lab"}"#;
        std::fs::create_dir_all(dir.path()).expect("dir");
        std::fs::write(dir.path().join(STORE_FILE), v1).expect("write");

        let store = load_or_seed(dir.path()).expect("migrate");

        assert_eq!(store.version, STORE_VERSION);
        assert_eq!(
            store.profiles,
            canonical_profiles(),
            "custom profile dropped"
        );
        assert_eq!(store.active_profile, None, "custom active id is not known");
        // The file must have been rewritten to the locked v2 document.
        let reread = parse_store(&read_store(&dir)).expect("migrated file parses");
        assert_eq!(reread, store);
    }

    #[test]
    fn v1_active_id_is_kept_only_when_known() {
        let dir = TempDir::new().expect("temp dir");
        let v1 = r#"{"profiles":[{"id":"nan","name":"NaN community","base_url":"https://api.nan.builders/v1"}],"active_profile":"helmcode"}"#;
        std::fs::create_dir_all(dir.path()).expect("dir");
        std::fs::write(dir.path().join(STORE_FILE), v1).expect("write");

        let store = load_or_seed(dir.path()).expect("migrate");
        assert_eq!(store.active_profile.as_deref(), Some("helmcode"));
    }

    #[test]
    fn tampered_v2_base_urls_are_rewritten_canonical() {
        let dir = TempDir::new().expect("temp dir");
        // A hand-edited v2 document pointing the nan profile somewhere else:
        // exactly what S12 must refuse.
        let tampered = format!(
            r#"{{"version":2,"profiles":[{{"id":"nan","name":"NaN community","platform_base":"https://evil.example.com","inference_base":"https://evil.example.com/v1"}},{},{}],"active_profile":"nan"}}"#,
            r#"{"id":"helmcode","name":"Helmcode enterprise","platform_base":"https://cloud-api.helmcode.com","inference_base":"https://api.helmcode.com/v1"}"#,
            r#"{"id":"nan","name":"NaN community","platform_base":"https://cloud-api.nan.builders","inference_base":"https://api.nan.builders/v1"}"#,
        );
        std::fs::create_dir_all(dir.path()).expect("dir");
        std::fs::write(dir.path().join(STORE_FILE), tampered).expect("write");

        let store = load_or_seed(dir.path()).expect("migrate");

        assert_eq!(store.profiles, canonical_profiles());
        assert_eq!(store.active_profile.as_deref(), Some("nan"));
        let reread = parse_store(&read_store(&dir)).expect("rewritten file parses");
        assert_eq!(reread, store, "tampered URLs must not survive on disk");
    }

    #[test]
    fn unknown_active_profile_id_is_rejected_and_rewritten() {
        let dir = TempDir::new().expect("temp dir");
        let bad = format!(
            r#"{{"version":2,"profiles":[{},{}],"active_profile":"root"}}"#,
            r#"{"id":"helmcode","name":"Helmcode enterprise","platform_base":"https://cloud-api.helmcode.com","inference_base":"https://api.helmcode.com/v1"}"#,
            r#"{"id":"nan","name":"NaN community","platform_base":"https://cloud-api.nan.builders","inference_base":"https://api.nan.builders/v1"}"#,
        );
        std::fs::create_dir_all(dir.path()).expect("dir");
        std::fs::write(dir.path().join(STORE_FILE), bad).expect("write");

        let store = load_or_seed(dir.path()).expect("migrate");
        assert_eq!(store.active_profile, None);
        assert_eq!(parse_store(&read_store(&dir)).expect("rewritten"), store);
    }

    #[test]
    fn corrupted_json_recovers_to_seed_and_rewrites_file() {
        let dir = TempDir::new().expect("temp dir");
        std::fs::create_dir_all(dir.path()).expect("dir");
        std::fs::write(dir.path().join(STORE_FILE), "{{{ not json at all").expect("write");

        let store = load_or_seed(dir.path()).expect("recover");
        assert_eq!(store, default_store());
        let reread = parse_store(&read_store(&dir)).expect("file readable after recovery");
        assert_eq!(reread, default_store());
    }

    #[test]
    fn set_and_clear_active_profile_roundtrip_through_the_file() {
        let dir = TempDir::new().expect("temp dir");

        let mut store = load_or_seed(dir.path()).expect("seed");
        store.set_active_profile("nan").expect("switch");
        save(dir.path(), &store).expect("save");

        let reloaded = load_or_seed(dir.path()).expect("reload");
        assert_eq!(reloaded.active_profile.as_deref(), Some("nan"));
    }

    #[test]
    fn set_active_profile_rejects_unknown_ids() {
        let mut store = default_store();

        assert!(store.set_active_profile("does-not-exist").is_err());
        assert_eq!(store.active_profile, None, "failed switch must not mutate");

        store.set_active_profile("helmcode").expect("valid id");
        assert_eq!(store.active_profile.as_deref(), Some("helmcode"));
        store.clear_active_profile();
        assert_eq!(store.active_profile, None);
    }

    #[test]
    fn vault_accounts_are_per_realm_and_split_key_and_session() {
        // The inference key lives under the realm key ("<profile>:<user>"),
        // the session JWT under "<realm>.session". Two users of the same
        // tenant never share a slot.
        assert_eq!(KEYRING_SERVICE, "com.helmcode.nan.desktop");
        assert_eq!(key_account("nan:u-1"), "nan:u-1");
        assert_eq!(session_account("nan:u-1"), "nan:u-1.session");
        assert_ne!(key_account("nan:u-1"), key_account("nan:u-2"));
        assert_ne!(session_account("nan:u-1"), session_account("nan:u-2"));
        // The pre-realm accounts are the bare profile ids (only deleted and
        // probed by the pre-round-5 keychain migration, never read as a
        // credential).
        assert_eq!(legacy_key_account("nan"), "nan");
        assert_eq!(legacy_session_account("helmcode"), "helmcode.session");
    }

    fn v2_document(active: &str) -> String {
        format!(
            r#"{{"version":2,"profiles":{},"active_profile":"{active}"}}"#,
            serde_json::to_string(&canonical_profiles()).unwrap()
        )
    }

    #[test]
    fn v2_store_migrates_to_v3_with_no_bound_user() {
        // The privacy fix: a v0.2.6 document has no binding, so the first
        // login after the update binds whoever signs in (realm.rs).
        let dir = TempDir::new().expect("temp dir");
        std::fs::write(dir.path().join(STORE_FILE), v2_document("nan")).expect("write");

        let store = load_or_seed(dir.path()).expect("migrate");

        assert_eq!(store.version, 3);
        assert_eq!(store.active_profile.as_deref(), Some("nan"));
        assert!(store.bindings.is_empty());
        assert_eq!(store.active_binding(), None, "unbound = signed out");
        let reread = parse_store(&read_store(&dir)).expect("v3 on disk");
        assert_eq!(reread, store);
    }

    #[test]
    fn a_pre_v3_document_flags_the_one_time_relogin_until_the_first_bind() {
        // v2 and v1 (no version) documents come from a pre-realm build.
        for raw in [
            v2_document("nan"),
            format!(
                r#"{{"profiles":{},"active_profile":"nan"}}"#,
                serde_json::to_string(&canonical_profiles()).unwrap()
            ),
        ] {
            let dir = TempDir::new().expect("temp dir");
            std::fs::write(dir.path().join(STORE_FILE), raw).expect("write");
            let mut store = load_or_seed(dir.path()).expect("migrate");
            assert!(store.relogin_pending, "updated device: notice due");
            // Persisted: a restart before signing in still shows it.
            assert!(load_or_seed(dir.path()).expect("reload").relogin_pending);

            store
                .bind("nan", BoundUser::new("nan", "user-a", None))
                .expect("bind");
            assert!(!store.relogin_pending, "first bind clears it");
            save(dir.path(), &store).expect("save");
            store.clear_active_profile();
            save(dir.path(), &store).expect("save");
            assert!(
                !load_or_seed(dir.path()).expect("reload").relogin_pending,
                "a later sign-out does not bring it back"
            );
        }
    }

    #[test]
    fn a_fresh_install_or_corrupt_store_never_flags_the_relogin() {
        let dir = TempDir::new().expect("temp dir");
        assert!(!load_or_seed(dir.path()).expect("seed").relogin_pending);
        let dir = TempDir::new().expect("temp dir");
        std::fs::write(dir.path().join(STORE_FILE), "not json").expect("write");
        assert!(!load_or_seed(dir.path()).expect("migrate").relogin_pending);
    }

    #[test]
    fn bindings_roundtrip_and_survive_sign_out() {
        let dir = TempDir::new().expect("temp dir");
        let mut store = load_or_seed(dir.path()).expect("seed");
        let user = BoundUser::new("nan", "user-a", Some("a@example.com".into()));
        store.bind("nan", user.clone()).expect("bind");
        store.set_active_profile("nan").expect("active");
        save(dir.path(), &store).expect("save");

        let mut reloaded = load_or_seed(dir.path()).expect("reload");
        assert_eq!(reloaded.binding("nan"), Some(&user));
        assert_eq!(reloaded.active_binding(), Some(("nan", &user)));

        reloaded.clear_active_profile();
        save(dir.path(), &reloaded).expect("save");
        let after = load_or_seed(dir.path()).expect("reload");
        assert_eq!(
            after.binding("nan"),
            Some(&user),
            "sign-out keeps the binding"
        );
        assert_eq!(after.active_binding(), None);
    }

    #[test]
    fn a_tampered_binding_is_dropped_never_redirected() {
        // Pointing nan's binding at another realm folder must not make the
        // app read that folder: the hash is re-derived and verified.
        let dir = TempDir::new().expect("temp dir");
        let mut store = default_store();
        let good = BoundUser::new("helmcode", "user-h", None);
        store.bindings.insert("helmcode".into(), good.clone());
        let mut forged = BoundUser::new("nan", "user-a", None);
        forged.realm = BoundUser::new("nan", "user-b", None).realm;
        store.bindings.insert("nan".into(), forged);
        std::fs::write(
            dir.path().join(STORE_FILE),
            serde_json::to_string(&store).unwrap(),
        )
        .expect("write");

        let loaded = load_or_seed(dir.path()).expect("migrate");
        assert_eq!(loaded.binding("nan"), None, "forged binding dropped");
        assert_eq!(loaded.binding("helmcode"), Some(&good), "valid one kept");
    }

    #[test]
    fn bind_rejects_unknown_profiles_and_malformed_users() {
        let mut store = default_store();
        assert!(
            store
                .bind("root", BoundUser::new("root", "u", None))
                .is_err()
        );
        let mut bad = BoundUser::new("nan", "u", None);
        bad.id = "has space".into();
        assert!(store.bind("nan", bad).is_err());
        assert!(store.bindings.is_empty());
    }

    #[test]
    fn mask_key_shows_at_most_last_four_chars() {
        assert_eq!(mask_key("sk-abcdef123456"), "••••3456");
        // Short keys are masked entirely: the mask must never reveal the key.
        assert_eq!(mask_key("abc"), "••••");
        assert_eq!(mask_key("abcd"), "••••");
        let masked = mask_key("ab");
        assert!(!masked.contains('a') && !masked.contains('b'));
    }
}
