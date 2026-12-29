//! Choose the OAuth identity before opening the browser.
use super::{
    AuthorizeOutcome,
    flow::{CLIENT_NAME, ClientSettings},
    loopback::Loopback,
    storage::{self, Registration},
};
use crate::credentials::CredentialStore as Vault;
use rmcp::transport::auth::{AuthError, AuthorizationManager, AuthorizationMetadata};

pub(super) const DOCUMENT: &str = "https://helmcode.com/oauth/desktop.json";

pub(super) struct Identity {
    pub loopback: Loopback,
    /// None delegates URL-based client identification to rmcp.
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub registration: Option<Registration>,
}

pub(super) async fn select(
    manager: &mut AuthorizationManager,
    metadata: AuthorizationMetadata,
    settings: &ClientSettings,
    vault: &'static dyn Vault,
    account: &str,
    generation: u64,
    url: &str,
) -> Result<Identity, AuthorizeOutcome> {
    use AuthorizeOutcome::{Failed, NoRegistration};
    let cimd = cfg!(feature = "desktop-cimd")
        && metadata
            .additional_fields
            .get("client_id_metadata_document_supported")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
    manager.set_metadata(metadata.clone());
    if settings.client_id.is_some() || cimd {
        return Ok(Identity {
            loopback: Loopback::bind().await.map_err(|_| Failed)?,
            client_id: settings.client_id.clone(),
            client_secret: settings
                .client_id
                .as_ref()
                .and(settings.client_secret.clone()),
            registration: None,
        });
    }
    let endpoint = metadata.registration_endpoint.ok_or(NoRegistration)?;
    let scopes = if settings.scopes.is_empty() {
        manager.select_initial_scopes(&[]).await
    } else {
        settings.scopes.clone()
    };
    let account = account.to_owned();
    let resource = storage::resource_of(url);
    let saved = storage::blocking(move || storage::read(vault, &account, &resource, generation))
        .await
        .map_err(|_| Failed)?;
    if let Some(entry) = saved
        && let Some(previous) = entry.registration
        && metadata.issuer.as_ref() == Some(&previous.issuer)
        && previous.token_endpoint == metadata.token_endpoint
        && previous.authorization_endpoint == metadata.authorization_endpoint
        && previous.registration_endpoint == endpoint
        && previous.scopes == scopes
        && previous.port >= 1024
        && let Ok(loopback) = Loopback::at_port(previous.port).await
    {
        return Ok(Identity {
            loopback,
            client_id: Some(entry.credentials.client_id),
            client_secret: entry.client_secret,
            registration: Some(previous),
        });
    }
    let loopback = Loopback::bind().await.map_err(|_| Failed)?;
    let refs: Vec<_> = scopes.iter().map(String::as_str).collect();
    let client = manager
        .register_client(CLIENT_NAME, &loopback.redirect_uri(), &refs)
        .await
        .map_err(|e| match e {
            AuthError::RegistrationFailed(_) => NoRegistration,
            _ => Failed,
        })?;
    let registration = Registration {
        issuer: metadata.issuer.unwrap_or_default(),
        authorization_endpoint: metadata.authorization_endpoint,
        token_endpoint: metadata.token_endpoint,
        registration_endpoint: endpoint,
        scopes,
        port: loopback.port(),
    };
    Ok(Identity {
        loopback,
        client_id: Some(client.client_id),
        client_secret: client.client_secret,
        registration: Some(registration),
    })
}
