//! Connector secrets in the credential vault. Accounts are scoped by realm,
//! so another user of the same device never resolves them:
//! `connector:<realm>:<id>:bearer`, `connector:<realm>:<id>:header:<name>`,
//! `connector:<realm>:<id>:oauth` (OAuth tokens) and
//! `connector:<realm>:<id>:oauth_secret` (the OAuth client secret).
//! Secrets belong to the URL's origin: when an edit moves the connector to
//! another origin, the stored ones are deleted. OAuth tokens also belong to
//! the exact URL, client ID and scopes they were granted for.

use crate::credentials::{CredError, CredentialStore};

use super::model::{AuthKind, ConnectorDef, Origin};
use super::oauth;
use super::validate::{Draft, client_secret_kept, filled, same_origin, secrets_kept};

/// What a connection sends. `Debug` never prints a value.
#[derive(Clone, Default)]
pub struct Credentials {
    pub bearer: Option<String>,
    /// `(lowercase name, value)` pairs.
    pub headers: Vec<(String, String)>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("bearer", &self.bearer.as_ref().map(|_| "<redacted>"))
            .field(
                "headers",
                &self.headers.iter().map(|(n, _)| n).collect::<Vec<_>>(),
            )
            .finish()
    }
}

pub struct Secrets<'a> {
    store: &'a dyn CredentialStore,
    realm: &'a str,
}

impl<'a> Secrets<'a> {
    pub fn new(store: &'a dyn CredentialStore, realm: &'a str) -> Self {
        Self { store, realm }
    }

    fn account(&self, id: &str, part: &str) -> String {
        format!("connector:{}:{}:{}", self.realm, id, part)
    }

    fn bearer_account(&self, id: &str) -> String {
        self.account(id, "bearer")
    }

    fn header_account(&self, id: &str, name: &str) -> String {
        self.account(id, &format!("header:{name}"))
    }

    /// The vault account of the OAuth tokens of connector `id`.
    pub fn oauth_account(&self, id: &str) -> String {
        self.account(id, "oauth")
    }

    fn client_secret_account(&self, id: &str) -> String {
        self.account(id, "oauth_secret")
    }

    /// Every account `def` can own besides its OAuth tokens, which
    /// [`oauth::forget`] deletes with them.
    fn accounts(&self, def: &ConnectorDef) -> Vec<String> {
        let mut accounts = vec![
            self.bearer_account(&def.id),
            self.client_secret_account(&def.id),
        ];
        accounts.extend(
            def.header_names
                .iter()
                .map(|name| self.header_account(&def.id, name)),
        );
        accounts
    }

    /// The credentials to connect with: values typed in `draft` first, then
    /// the stored ones. `Ok(None)` when a required secret is missing.
    pub fn credentials(
        &self,
        def: &ConnectorDef,
        draft: Option<&Draft>,
    ) -> Result<Option<Credentials>, CredError> {
        match def.auth {
            AuthKind::Automatic | AuthKind::None => Ok(Some(Credentials::default())),
            AuthKind::Bearer => {
                let typed = draft.and_then(|d| filled(&d.bearer)).map(str::to_owned);
                let bearer = match typed {
                    Some(token) => Some(token),
                    None => self.store.get(&self.bearer_account(&def.id))?,
                };
                Ok(bearer.map(|token| Credentials {
                    bearer: Some(token),
                    headers: Vec::new(),
                }))
            }
            AuthKind::Headers => {
                let mut headers = Vec::new();
                for name in &def.header_names {
                    let value = match typed_header(draft, name) {
                        Some(value) => Some(value),
                        None => self.store.get(&self.header_account(&def.id, name))?,
                    };
                    match value {
                        Some(value) => headers.push((name.clone(), value)),
                        None => return Ok(None),
                    }
                }
                Ok(Some(Credentials {
                    bearer: None,
                    headers,
                }))
            }
        }
    }

    /// Store the secrets typed in `draft` for `def`.
    pub fn save(&self, def: &ConnectorDef, draft: &Draft) -> Result<(), CredError> {
        let one = |account: String, typed: &Option<String>| {
            let value = filled(typed).map(|value| (account, value.to_owned()));
            value.into_iter().collect()
        };
        let writes: Vec<(String, String)> = match def.auth {
            AuthKind::Bearer => one(self.bearer_account(&def.id), &draft.bearer),
            AuthKind::Headers => {
                let typed = |name: &String| {
                    let value = typed_header(Some(draft), name)?;
                    Some((self.header_account(&def.id, name), value))
                };
                def.header_names.iter().filter_map(typed).collect()
            }
            AuthKind::Automatic => one(
                self.client_secret_account(&def.id),
                &draft.oauth_client_secret,
            ),
            AuthKind::None => Vec::new(),
        };
        if writes.is_empty() {
            return Ok(());
        }
        let pairs: Vec<(&str, &str)> = writes
            .iter()
            .map(|(account, value)| (account.as_str(), value.as_str()))
            .collect();
        self.store.set_many(&pairs)
    }

    /// Type in `draft` the secrets it leaves blank to keep the ones stored
    /// for `previous`, so that they can be stored under another id.
    pub fn fill(&self, draft: &mut Draft, previous: &ConnectorDef) -> Result<(), CredError> {
        if secrets_kept(draft, Some(previous)).is_none() || draft.auth != previous.auth {
            return Ok(());
        }
        match draft.auth {
            AuthKind::Bearer if filled(&draft.bearer).is_none() => {
                draft.bearer = self.store.get(&self.bearer_account(&previous.id))?;
            }
            AuthKind::Headers => {
                for header in &mut draft.headers {
                    let name = header.name.trim().to_ascii_lowercase();
                    if filled(&header.value).is_none() && previous.header_names.contains(&name) {
                        header.value = self.store.get(&self.header_account(&previous.id, &name))?;
                    }
                }
            }
            AuthKind::Automatic
                if filled(&draft.oauth_client_secret).is_none()
                    && client_secret_kept(draft, Some(previous)) =>
            {
                draft.oauth_client_secret = self.client_secret(previous)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The vault account of the OAuth client secret of `def`, if it has
    /// one. Only personal connectors carry one.
    pub fn secret_account(&self, def: &ConnectorDef) -> Option<String> {
        let has_secret = def.auth == AuthKind::Automatic && def.oauth.has_secret;
        (has_secret && def.origin == Origin::Mine).then(|| self.client_secret_account(&def.id))
    }

    /// The OAuth client secret of `def`, if it has one.
    pub fn client_secret(&self, def: &ConnectorDef) -> Result<Option<String>, CredError> {
        match self.secret_account(def) {
            Some(account) => self.store.get(&account),
            None => Ok(None),
        }
    }

    /// "Sign out": delete the tokens and typed secrets of `def`. The OAuth
    /// client secret is part of the connector's settings and stays.
    pub fn sign_out(&self, def: &ConnectorDef) -> Result<(), CredError> {
        let keep = self.client_secret_account(&def.id);
        let accounts: Vec<String> = self
            .accounts(def)
            .into_iter()
            .filter(|account| *account != keep)
            .collect();
        oauth::forget(self.store, [self.oauth_account(&def.id)].into(), &accounts)
    }

    /// Delete every secret of `def`, on delete.
    pub fn delete_all(&self, def: &ConnectorDef) -> Result<(), CredError> {
        self.delete_every(std::slice::from_ref(def))
    }

    /// Delete every secret of all of `defs` or, if the vault refuses, none.
    pub fn delete_every(&self, defs: &[ConnectorDef]) -> Result<(), CredError> {
        let tokens = defs.iter().map(|def| self.oauth_account(&def.id));
        let others: Vec<String> = defs.iter().flat_map(|def| self.accounts(def)).collect();
        oauth::forget(self.store, tokens.collect(), &others)
    }
}

/// Whether the OAuth tokens stored for `previous` still apply to `def`: both
/// authorize automatically against the same URL with the same client ID and
/// scopes.
pub fn tokens_kept(def: &ConnectorDef, previous: Option<&ConnectorDef>) -> bool {
    previous.is_some_and(|p| {
        def.auth == AuthKind::Automatic
            && p.auth == AuthKind::Automatic
            && p.url == def.url
            && p.oauth.client_id == def.oauth.client_id
            && p.oauth.scopes == def.oauth.scopes
    })
}

/// Whether every credential stored for `previous` may be used for `def`,
/// which has the same id: they are for the same server, and none is left
/// that `def` does not name.
pub fn credentials_kept(def: &ConnectorDef, previous: &ConnectorDef) -> bool {
    same_origin(&def.url, &previous.url)
        && def.auth == previous.auth
        && def.header_names == previous.header_names
        && (def.auth != AuthKind::Automatic || tokens_kept(def, Some(previous)))
}

/// The value typed for header `name` (matched ignoring case), if any.
fn typed_header(draft: Option<&Draft>, name: &str) -> Option<String> {
    draft?
        .headers
        .iter()
        .find(|h| h.name.trim().eq_ignore_ascii_case(name))
        .and_then(|h| filled(&h.value))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::model::OAuthSettings;
    use crate::connectors::test_support::MemoryStore;

    fn def(auth: AuthKind, headers: &[&str]) -> ConnectorDef {
        ConnectorDef {
            id: "c1".into(),
            name: "Docs".into(),
            url: "https://x.test/mcp".into(),
            origin: Origin::Mine,
            auth,
            header_names: headers.iter().map(|h| h.to_string()).collect(),
            oauth: Default::default(),
        }
    }

    fn bearer_draft(token: Option<&str>) -> Draft {
        Draft {
            name: "Docs".into(),
            url: "https://x.test/mcp".into(),
            auth: AuthKind::Bearer,
            bearer: token.map(str::to_owned),
            ..Draft::default()
        }
    }

    #[test]
    fn credentials_stay_with_the_server_and_the_way_to_sign_in() {
        let automatic = def(AuthKind::Automatic, &[]);
        let bearer = def(AuthKind::Bearer, &[]);
        let headers = def(AuthKind::Headers, &["x-key"]);
        let at = |def: &ConnectorDef, url: &str| ConnectorDef {
            url: url.into(),
            name: "Other".into(),
            ..def.clone()
        };
        for def in [&automatic, &bearer, &headers] {
            assert!(credentials_kept(&at(def, &def.url), def));
            assert!(!credentials_kept(&at(def, "https://y.test/mcp"), def));
        }
        // OAuth tokens are for one URL; the others, for the whole server.
        assert!(credentials_kept(&at(&bearer, "https://x.test/v2"), &bearer));
        assert!(!credentials_kept(
            &at(&automatic, "https://x.test/v2"),
            &automatic
        ));
        assert!(!credentials_kept(&automatic, &bearer));
        assert!(!credentials_kept(
            &def(AuthKind::Headers, &["x-other"]),
            &headers
        ));
        let mut client = automatic.clone();
        client.oauth.client_id = Some("other".into());
        assert!(!credentials_kept(&client, &automatic));
    }

    #[test]
    fn a_saved_bearer_is_read_back_only_in_the_same_realm() {
        let store = MemoryStore::default();
        let d = def(AuthKind::Bearer, &[]);
        Secrets::new(&store, "realmA")
            .save(&d, &bearer_draft(Some("tok")))
            .unwrap();
        assert_eq!(
            store.get("connector:realmA:c1:bearer").unwrap().as_deref(),
            Some("tok")
        );
        let mine = Secrets::new(&store, "realmA")
            .credentials(&d, None)
            .unwrap()
            .unwrap();
        assert_eq!(mine.bearer.as_deref(), Some("tok"));
        assert!(
            Secrets::new(&store, "realmB")
                .credentials(&d, None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_blank_client_secret_goes_along_only_with_the_same_client() {
        let store = MemoryStore::default();
        let secrets = Secrets::new(&store, "r");
        let mut previous = def(AuthKind::Automatic, &[]);
        previous.oauth.client_id = Some("app".into());
        previous.oauth.has_secret = true;
        let typed = Draft {
            auth: AuthKind::Automatic,
            oauth_client_id: Some("app".into()),
            oauth_client_secret: Some("s3cret".into()),
            ..bearer_draft(None)
        };
        secrets.save(&previous, &typed).unwrap();
        let filled_with = |client: &str, url: &str| {
            let mut draft = Draft {
                url: url.into(),
                oauth_client_id: Some(client.into()),
                oauth_client_secret: None,
                scopes: Some("read".into()),
                ..typed.clone()
            };
            secrets.fill(&mut draft, &previous).unwrap();
            draft.oauth_client_secret
        };
        let kept = filled_with("app", "https://x.test/v2");
        assert_eq!(kept.as_deref(), Some("s3cret"));
        assert_eq!(filled_with("other", "https://x.test/mcp"), None);
        assert_eq!(filled_with("app", "https://y.test/mcp"), None);
    }

    #[test]
    fn a_typed_value_wins_over_the_stored_one() {
        let store = MemoryStore::default();
        let d = def(AuthKind::Bearer, &[]);
        let secrets = Secrets::new(&store, "r");
        secrets.save(&d, &bearer_draft(Some("old"))).unwrap();
        let creds = secrets
            .credentials(&d, Some(&bearer_draft(Some("new"))))
            .unwrap()
            .unwrap();
        assert_eq!(creds.bearer.as_deref(), Some("new"));
        let kept = secrets
            .credentials(&d, Some(&bearer_draft(None)))
            .unwrap()
            .unwrap();
        assert_eq!(kept.bearer.as_deref(), Some("old"));
    }

    #[test]
    fn header_credentials_need_every_value() {
        let store = MemoryStore::default();
        let d = def(AuthKind::Headers, &["x-a", "x-b"]);
        let secrets = Secrets::new(&store, "r");
        store.set("connector:r:c1:header:x-a", "1").unwrap();
        assert!(secrets.credentials(&d, None).unwrap().is_none());
        store.set("connector:r:c1:header:x-b", "2").unwrap();
        let creds = secrets.credentials(&d, None).unwrap().unwrap();
        assert_eq!(
            creds.headers,
            vec![
                ("x-a".to_string(), "1".to_string()),
                ("x-b".to_string(), "2".to_string())
            ]
        );
    }

    #[test]
    fn delete_all_removes_every_secret() {
        let store = MemoryStore::default();
        let secrets = Secrets::new(&store, "r");
        let d = def(AuthKind::Headers, &["x-a"]);
        store.set("connector:r:c1:bearer", "t").unwrap();
        store.set("connector:r:c1:header:x-a", "1").unwrap();
        secrets.delete_all(&d).unwrap();
        assert!(store.is_empty());
        assert!(secrets.credentials(&d, None).unwrap().is_none());
    }

    /// A vault that deletes one account at a time and refuses several, all
    /// or nothing as the one of the app.
    #[derive(Default)]
    struct Refuses(MemoryStore);

    impl CredentialStore for Refuses {
        fn get(&self, account: &str) -> Result<Option<String>, CredError> {
            self.0.get(account)
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), CredError> {
            self.0.set(account, secret)
        }
        fn delete(&self, account: &str) -> Result<(), CredError> {
            self.0.delete(account)
        }
        fn delete_many(&self, _: &[&str]) -> Result<(), CredError> {
            Err(CredError::Io("refused".into()))
        }
    }

    #[test]
    fn a_refused_deletion_keeps_every_secret_of_every_connector() {
        let store = Refuses::default();
        let one = automatic(Some("app"), true);
        let two = ConnectorDef {
            id: "c2".into(),
            ..one.clone()
        };
        let kept: Vec<String> = ["c1", "c2"]
            .iter()
            .flat_map(|id| {
                ["oauth", "client-secret"].map(|kind| format!("connector:r:{id}:{kind}"))
            })
            .collect();
        for account in &kept {
            store.set(account, "s").unwrap();
        }
        let secrets = Secrets::new(&store, "r");
        assert!(secrets.delete_every(&[one, two]).is_err());
        for account in &kept {
            assert!(store.get(account).unwrap().is_some(), "{account}");
        }
    }

    fn automatic(client_id: Option<&str>, has_secret: bool) -> ConnectorDef {
        ConnectorDef {
            auth: AuthKind::Automatic,
            oauth: OAuthSettings {
                client_id: client_id.map(str::to_owned),
                scopes: Vec::new(),
                has_secret,
            },
            ..def(AuthKind::Automatic, &[])
        }
    }

    fn oauth_draft(secret: Option<&str>) -> Draft {
        Draft {
            auth: AuthKind::Automatic,
            oauth_client_id: Some("app".into()),
            oauth_client_secret: secret.map(str::to_owned),
            ..bearer_draft(None)
        }
    }

    #[test]
    fn sign_out_keeps_the_client_secret_and_drops_the_tokens() {
        let store = MemoryStore::default();
        let secrets = Secrets::new(&store, "r");
        let d = automatic(Some("app"), true);
        secrets.save(&d, &oauth_draft(Some("cs"))).unwrap();
        store.set("connector:r:c1:oauth", "{}").unwrap();
        assert_eq!(secrets.client_secret(&d).unwrap().as_deref(), Some("cs"));
        secrets.sign_out(&d).unwrap();
        assert_eq!(store.get("connector:r:c1:oauth").unwrap(), None);
        assert_eq!(secrets.client_secret(&d).unwrap().as_deref(), Some("cs"));
        secrets.delete_all(&d).unwrap();
        assert!(store.is_empty());
    }

    #[test]
    fn tokens_stay_only_for_the_same_url_and_client() {
        let before = automatic(Some("app"), false);
        assert!(tokens_kept(&before, Some(&before)));
        assert!(!tokens_kept(&before, None));
        let other_client = automatic(Some("other"), false);
        assert!(!tokens_kept(&other_client, Some(&before)));
        let mut moved = before.clone();
        moved.url = "https://x.test/other".into();
        assert!(!tokens_kept(&moved, Some(&before)));
    }

    #[test]
    fn a_shared_connector_never_reads_a_client_secret() {
        let store = MemoryStore::default();
        let secrets = Secrets::new(&store, "r");
        store.set("connector:r:c1:oauth_secret", "cs").unwrap();
        let mut d = automatic(Some("app"), true);
        d.origin = Origin::Shared;
        assert_eq!(secrets.client_secret(&d).unwrap(), None);
    }

    #[test]
    fn debug_never_prints_secret_values() {
        let creds = Credentials {
            bearer: Some("s3cret".into()),
            headers: vec![("x-key".into(), "v4lue".into())],
        };
        let printed = format!("{creds:?}");
        assert!(!printed.contains("s3cret"));
        assert!(!printed.contains("v4lue"));
        assert!(printed.contains("x-key"));
    }
}
