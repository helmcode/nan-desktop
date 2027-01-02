//! OAuth clients that come with the app, for services whose authorization
//! server only accepts clients registered in advance. To support another
//! service, add its client here and pass its secret to the build.
//!
//! A secret inside a desktop app can be extracted, so it identifies the app
//! and protects nothing: include one only if the service allows it.

use super::ClientSettings;
use super::storage::resource_of;

/// A client registered with a service, and the MCP servers it is for.
struct Client {
    id: &'static str,
    /// Set by the build. Without it the client is not used.
    secret: Option<&'static str>,
    servers: &'static [Server],
}

struct Server {
    url: &'static str,
    /// Requested unless the connector has scopes of its own.
    scopes: &'static [&'static str],
}

const CLIENTS: &[Client] = &[Client {
    id: "296375572677-tres0q18f0c54gtr2rra44qnus3mabru.apps.googleusercontent.com",
    secret: option_env!("GOOGLE_OAUTH_CLIENT_SECRET"),
    servers: &[
        Server {
            url: "https://gmailmcp.googleapis.com/mcp/v1",
            scopes: &["https://www.googleapis.com/auth/gmail.modify"],
        },
        Server {
            url: "https://drivemcp.googleapis.com/mcp/v1",
            scopes: &[
                "https://www.googleapis.com/auth/drive.readonly",
                "https://www.googleapis.com/auth/drive.file",
            ],
        },
        Server {
            url: "https://calendarmcp.googleapis.com/mcp/v1",
            scopes: &[
                "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
                "https://www.googleapis.com/auth/calendar.events",
            ],
        },
        Server {
            url: "https://sheetsmcp.googleapis.com/mcp/v1",
            scopes: &["https://www.googleapis.com/auth/spreadsheets"],
        },
        Server {
            url: "https://docsmcp.googleapis.com/mcp/v1",
            scopes: &["https://www.googleapis.com/auth/documents"],
        },
        Server {
            url: "https://analyticsdata.googleapis.com/mcp/v1",
            scopes: &["https://www.googleapis.com/auth/analytics.readonly"],
        },
    ],
}];

/// The client and scopes for the server at `url`, if the app comes with
/// them. A build without the client's secret only gives the scopes.
pub fn built_in(url: &str) -> Option<ClientSettings> {
    find(CLIENTS, url)
}

fn find(clients: &[Client], url: &str) -> Option<ClientSettings> {
    let wanted = address(url);
    clients.iter().find_map(|client| {
        let server = client.servers.iter().find(|s| address(s.url) == wanted)?;
        let secret = client.secret.map(str::trim).filter(|s| !s.is_empty());
        Some(ClientSettings {
            client_id: secret.map(|_| client.id.to_owned()),
            client_secret: secret.map(str::to_owned),
            scopes: server.scopes.iter().map(|s| (*s).to_owned()).collect(),
        })
    })
}

fn address(url: &str) -> String {
    resource_of(url.trim()).trim_end_matches('/').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn client(secret: Option<&'static str>) -> Client {
        Client {
            id: "app",
            secret,
            servers: &[Server {
                url: "https://mcp.example/v1",
                scopes: &["read"],
            }],
        }
    }

    #[test]
    fn a_listed_server_gets_its_client_and_scopes() {
        let clients = [client(Some("s3cret"))];
        for url in ["https://mcp.example/v1", " https://MCP.example/v1/ "] {
            let found = find(&clients, url).unwrap();
            assert_eq!(found.client_id.as_deref(), Some("app"));
            assert_eq!(found.client_secret.as_deref(), Some("s3cret"));
            assert_eq!(found.scopes, ["read"]);
        }
    }

    #[test]
    fn other_addresses_get_nothing() {
        let clients = [client(Some("s3cret"))];
        for url in [
            "https://mcp.example/v2",
            "http://mcp.example/v1",
            "https://mcp.example.evil.test/v1",
            "https://mcp.example:8443/v1",
            "not a url",
        ] {
            assert!(find(&clients, url).is_none(), "{url}");
        }
    }

    #[test]
    fn without_a_secret_only_the_scopes_are_given() {
        for secret in [None, Some(""), Some("  ")] {
            let found = find(&[client(secret)], "https://mcp.example/v1").unwrap();
            assert_eq!(found.client_id, None);
            assert_eq!(found.client_secret, None);
            assert_eq!(found.scopes, ["read"]);
        }
    }

    /// Each service shows its scopes to the user and reviews them one by one:
    /// adding one here must be a decision, not a side effect.
    #[test]
    fn mail_and_calendar_ask_only_for_the_scopes_they_need() {
        for (url, scopes) in [
            (
                "https://gmailmcp.googleapis.com/mcp/v1",
                &["https://www.googleapis.com/auth/gmail.modify"][..],
            ),
            (
                "https://calendarmcp.googleapis.com/mcp/v1",
                &[
                    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
                    "https://www.googleapis.com/auth/calendar.events",
                ][..],
            ),
        ] {
            assert_eq!(built_in(url).unwrap().scopes, scopes, "{url}");
        }
    }

    #[test]
    fn every_listed_server_is_https_and_listed_once() {
        let urls: Vec<_> = CLIENTS
            .iter()
            .flat_map(|client| client.servers)
            .map(|server| server.url)
            .collect();
        for url in &urls {
            assert!(url.starts_with("https://"), "{url}");
            assert_eq!(urls.iter().filter(|other| *other == url).count(), 1);
            assert!(!built_in(url).unwrap().scopes.is_empty(), "{url}");
        }
    }
}
