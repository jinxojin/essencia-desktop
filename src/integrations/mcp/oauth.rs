//! OAuth 2.1 + PKCE (`S256`) + RFC 7591 Dynamic Client Registration for
//! Essential Space MCP (`docs/MCP_SPEC.md`).
//!
//! Supports both:
//! 1. Automatic desktop browser login with an ephemeral `127.0.0.1` loopback
//!    HTTP listener (RFC 8252).
//! 2. Manual callback URL paste (for headless, Wayland, or remote-browser use).

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use uuid::Uuid;

use super::types::{
    ALL_ESSENTIAL_SCOPES, DEFAULT_MCP_ENDPOINT, DEFAULT_RESOURCE_METADATA_URL, GrantedScopes,
    McpError, OAuthSession, now_unix_secs,
};

/// Default client name registered via RFC 7591.
pub const OAUTH_CLIENT_NAME: &str = "Open Essential Desktop";
/// Default manual fallback redirect URI when no loopback port is bound.
pub const MANUAL_REDIRECT_URI: &str = "http://127.0.0.1:49152/callback";

/// RFC 9728 Protected Resource Metadata payload.
#[derive(Debug, Clone, Deserialize)]
pub struct ResourceMetadata {
    pub resource: String,
    pub authorization_servers: Vec<String>,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
}

/// RFC 8414 Authorization Server Metadata payload.
#[derive(Debug, Clone, Deserialize)]
pub struct AuthServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RegistrationResponse {
    client_id: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    scope: Option<String>,
}

/// Active PKCE OAuth flow awaiting user authorization in a browser.
///
/// Redacts `code_verifier` in [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct PendingOAuthFlow {
    pub endpoint: String,
    pub issuer: String,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    pub redirect_uri: String,
    pub code_verifier: String,
    pub state: String,
    pub auth_url: String,
}

impl fmt::Debug for PendingOAuthFlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingOAuthFlow")
            .field("endpoint", &self.endpoint)
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("redirect_uri", &self.redirect_uri)
            .field("code_verifier", &"[REDACTED]")
            .field("state", &self.state)
            .finish()
    }
}

/// Generate a high-entropy 64-char base64url PKCE verifier (RFC 7636).
pub fn generate_pkce_verifier() -> String {
    let mut bytes = [0u8; 48];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..32].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[32..48].copy_from_slice(Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Compute the RFC 7636 `S256` code challenge for a verifier.
pub fn pkce_s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Generate a random OAuth CSRF `state` token.
pub fn generate_state() -> String {
    let mut bytes = [0u8; 24];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..24].copy_from_slice(&Uuid::new_v4().as_bytes()[..8]);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Derive the RFC 9728 protected-resource metadata URL from an MCP endpoint.
pub fn resource_metadata_url(endpoint: &str) -> Result<String, McpError> {
    if endpoint == DEFAULT_MCP_ENDPOINT {
        return Ok(DEFAULT_RESOURCE_METADATA_URL.to_owned());
    }
    let parsed = Url::parse(endpoint)
        .map_err(|err| McpError::OAuth(format!("invalid MCP endpoint URL: {err}")))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| McpError::OAuth("MCP endpoint missing host".to_owned()))?;
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = parsed.path().trim_start_matches('/');
    if path.is_empty() {
        Ok(format!(
            "{}://{host}{port}/.well-known/oauth-protected-resource",
            parsed.scheme()
        ))
    } else {
        Ok(format!(
            "{}://{host}{port}/.well-known/oauth-protected-resource/{path}",
            parsed.scheme()
        ))
    }
}

/// Discover RFC 9728 + RFC 8414 OAuth metadata for an MCP endpoint.
pub async fn discover_metadata(
    http: &reqwest::Client,
    endpoint: &str,
) -> Result<(ResourceMetadata, AuthServerMetadata), McpError> {
    let meta_url = resource_metadata_url(endpoint)?;
    let res_meta: ResourceMetadata = http
        .get(&meta_url)
        .send()
        .await
        .map_err(|err| McpError::Network(err.to_string()))?
        .error_for_status()
        .map_err(|err| McpError::OAuth(format!("resource metadata discovery failed: {err}")))?
        .json()
        .await
        .map_err(|err| McpError::OAuth(format!("invalid resource metadata JSON: {err}")))?;

    let auth_server = res_meta
        .authorization_servers
        .first()
        .ok_or_else(|| McpError::OAuth("no authorization_servers advertised".to_owned()))?
        .trim_end_matches('/');

    let as_url = format!("{auth_server}/.well-known/oauth-authorization-server");
    let as_meta: AuthServerMetadata = http
        .get(&as_url)
        .send()
        .await
        .map_err(|err| McpError::Network(err.to_string()))?
        .error_for_status()
        .map_err(|err| McpError::OAuth(format!("auth-server metadata discovery failed: {err}")))?
        .json()
        .await
        .map_err(|err| McpError::OAuth(format!("invalid auth-server metadata JSON: {err}")))?;

    Ok((res_meta, as_meta))
}

/// Register a public native client via RFC 7591 and build the PKCE auth URL.
pub async fn begin_oauth_flow(
    http: &reqwest::Client,
    endpoint: &str,
    redirect_uri: &str,
) -> Result<PendingOAuthFlow, McpError> {
    let (res_meta, as_meta) = discover_metadata(http, endpoint).await?;
    let reg_endpoint = as_meta.registration_endpoint.as_deref().ok_or_else(|| {
        McpError::OAuth("authorization server does not advertise registration_endpoint".to_owned())
    })?;

    let reg_body = serde_json::json!({
        "client_name": OAUTH_CLIENT_NAME,
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });

    let reg_resp: RegistrationResponse = http
        .post(reg_endpoint)
        .json(&reg_body)
        .send()
        .await
        .map_err(|err| McpError::Network(err.to_string()))?
        .error_for_status()
        .map_err(|err| McpError::OAuth(format!("dynamic client registration failed: {err}")))?
        .json()
        .await
        .map_err(|err| McpError::OAuth(format!("invalid registration JSON: {err}")))?;

    let verifier = generate_pkce_verifier();
    let challenge = pkce_s256_challenge(&verifier);
    let state = generate_state();

    let requested_scopes: Vec<&str> = if res_meta.scopes_supported.is_empty() {
        ALL_ESSENTIAL_SCOPES.to_vec()
    } else {
        res_meta
            .scopes_supported
            .iter()
            .map(String::as_str)
            .filter(|s| *s != "__default__")
            .collect()
    };

    let mut auth_url = Url::parse(&as_meta.authorization_endpoint)
        .map_err(|err| McpError::OAuth(format!("invalid authorization_endpoint URL: {err}")))?;
    auth_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &reg_resp.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", &requested_scopes.join(" "))
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("resource", &res_meta.resource);

    Ok(PendingOAuthFlow {
        endpoint: res_meta.resource,
        issuer: as_meta.issuer,
        token_endpoint: as_meta.token_endpoint,
        revocation_endpoint: as_meta.revocation_endpoint,
        client_id: reg_resp.client_id,
        redirect_uri: redirect_uri.to_owned(),
        code_verifier: verifier,
        state,
        auth_url: auth_url.to_string(),
    })
}

/// Validate a callback URL (or raw query/code string) against expected `state`
/// and RFC 9207 `iss`, returning the authorization `code`.
pub fn parse_callback_input(
    raw_input: &str,
    expected_state: &str,
    expected_issuer: &str,
) -> Result<String, McpError> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        return Err(McpError::OAuth("callback URL is empty".to_owned()));
    }

    let query_pairs: Vec<(String, String)> = if trimmed.contains("://") {
        let parsed = Url::parse(trimmed)
            .map_err(|err| McpError::OAuth(format!("invalid callback URL: {err}")))?;
        parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    } else if trimmed.contains("code=") || trimmed.contains("error=") {
        let fake = format!(
            "http://127.0.0.1/callback?{}",
            trimmed.trim_start_matches('?')
        );
        let parsed = Url::parse(&fake)
            .map_err(|err| McpError::OAuth(format!("invalid callback query: {err}")))?;
        parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    } else {
        return Ok(trimmed.to_owned());
    };

    let find = |key: &str| -> Option<&str> {
        query_pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };

    if let Some(error) = find("error") {
        let desc = find("error_description").unwrap_or("authorization denied");
        return Err(McpError::OAuth(format!("{error}: {desc}")));
    }

    // `state` is MANDATORY on the callback path (RFC 6749): a callback
    // without it cannot be tied to a pending flow and is rejected exactly
    // like a mismatch. The bare-code manual-paste path above never reaches
    // this check.
    match find("state") {
        Some(state) if state == expected_state => {}
        _ => {
            return Err(McpError::OAuth(
                "OAuth state missing or mismatch — start a fresh sign-in".to_owned(),
            ));
        }
    }

    if let Some(iss) = find("iss")
        && iss.trim_end_matches('/') != expected_issuer.trim_end_matches('/')
    {
        return Err(McpError::OAuth(format!("unexpected OAuth issuer '{iss}'")));
    }

    find("code")
        .filter(|c| !c.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| McpError::OAuth("callback URL does not contain a code parameter".to_owned()))
}

/// Exchange an authorization `code` + PKCE `code_verifier` for tokens.
pub async fn exchange_code(
    http: &reqwest::Client,
    flow: &PendingOAuthFlow,
    code: &str,
) -> Result<OAuthSession, McpError> {
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", flow.redirect_uri.as_str()),
        ("client_id", flow.client_id.as_str()),
        ("code_verifier", flow.code_verifier.as_str()),
        ("resource", flow.endpoint.as_str()),
    ];

    let resp = http
        .post(&flow.token_endpoint)
        .form(&form)
        .send()
        .await
        .map_err(|err| McpError::Network(err.to_string()))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(McpError::OAuth(format!(
            "token exchange returned HTTP {}: {}",
            status.as_u16(),
            truncate_error(&body)
        )));
    }

    let tok: TokenResponse = resp
        .json()
        .await
        .map_err(|err| McpError::OAuth(format!("invalid token response JSON: {err}")))?;

    let ttl = tok.expires_in.unwrap_or(1800);
    let scopes = tok
        .scope
        .as_deref()
        .map(GrantedScopes::from_scope_string)
        .unwrap_or_default();

    Ok(OAuthSession {
        endpoint: flow.endpoint.clone(),
        issuer: flow.issuer.clone(),
        token_endpoint: flow.token_endpoint.clone(),
        revocation_endpoint: flow.revocation_endpoint.clone(),
        client_id: flow.client_id.clone(),
        access_token: tok.access_token,
        refresh_token: tok.refresh_token,
        expires_at_unix: now_unix_secs().saturating_add(ttl),
        scopes,
    })
}

/// Silently renew an access token using `refresh_token`.
pub async fn refresh_session(
    http: &reqwest::Client,
    session: &OAuthSession,
) -> Result<OAuthSession, McpError> {
    let refresh_token = session
        .refresh_token
        .as_deref()
        .ok_or_else(|| McpError::Unauthorized("no refresh token available".to_owned()))?;

    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", session.client_id.as_str()),
        ("resource", session.endpoint.as_str()),
    ];

    let resp = http
        .post(&session.token_endpoint)
        .form(&form)
        .send()
        .await
        .map_err(|err| McpError::Network(err.to_string()))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(McpError::Unauthorized(format!(
            "refresh failed with HTTP {}: {}",
            status.as_u16(),
            truncate_error(&body)
        )));
    }

    let tok: TokenResponse = resp
        .json()
        .await
        .map_err(|err| McpError::OAuth(format!("invalid refresh response JSON: {err}")))?;

    let ttl = tok.expires_in.unwrap_or(1800);
    let scopes = tok
        .scope
        .as_deref()
        .map(GrantedScopes::from_scope_string)
        .unwrap_or_else(|| session.scopes.clone());

    Ok(OAuthSession {
        endpoint: session.endpoint.clone(),
        issuer: session.issuer.clone(),
        token_endpoint: session.token_endpoint.clone(),
        revocation_endpoint: session.revocation_endpoint.clone(),
        client_id: session.client_id.clone(),
        access_token: tok.access_token,
        refresh_token: tok.refresh_token.or_else(|| session.refresh_token.clone()),
        expires_at_unix: now_unix_secs().saturating_add(ttl),
        scopes,
    })
}

/// Best-effort RFC 7009 token revocation on disconnect.
pub async fn revoke_session(
    http: &reqwest::Client,
    session: &OAuthSession,
) -> Result<(), McpError> {
    let Some(endpoint) = session.revocation_endpoint.as_deref() else {
        return Ok(());
    };
    let token = session
        .refresh_token
        .as_deref()
        .unwrap_or(session.access_token.as_str());
    let form = [("token", token), ("client_id", session.client_id.as_str())];
    let resp = http
        .post(endpoint)
        .form(&form)
        .send()
        .await
        .map_err(|err| McpError::Network(err.to_string()))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(McpError::OAuth(format!(
            "revocation returned HTTP {}",
            resp.status().as_u16()
        )))
    }
}

/// Bind an ephemeral loopback listener on `127.0.0.1:0` and return `(listener, redirect_uri)`.
pub async fn bind_loopback_listener() -> Result<(TcpListener, String), McpError> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|err| McpError::OAuth(format!("cannot bind loopback callback port: {err}")))?;
    let port = listener
        .local_addr()
        .map_err(|err| McpError::OAuth(format!("cannot read loopback port: {err}")))?
        .port();
    Ok((listener, format!("http://127.0.0.1:{port}/callback")))
}

/// Wait for a single browser GET callback on `listener` and return the callback URL.
pub async fn await_loopback_callback(
    listener: TcpListener,
    timeout: Duration,
) -> Result<String, McpError> {
    let port = listener
        .local_addr()
        .map_err(|err| McpError::OAuth(err.to_string()))?
        .port();

    let accept = tokio::time::timeout(timeout, async move {
        loop {
            let (mut socket, _) = listener
                .accept()
                .await
                .map_err(|err| McpError::OAuth(format!("loopback accept failed: {err}")))?;
            let mut buf = [0u8; 4096];
            let n = socket
                .read(&mut buf)
                .await
                .map_err(|err| McpError::OAuth(format!("loopback read failed: {err}")))?;
            let req_text = String::from_utf8_lossy(&buf[..n]);
            let first_line = req_text.lines().next().unwrap_or("");
            let target = first_line.split_whitespace().nth(1).unwrap_or("/");

            if target.starts_with("/callback") {
                let html = "<!doctype html><html><body style='background:#000;color:#fff;font-family:sans-serif;padding:2.5rem'>\
                    <h2 style='letter-spacing:0.06em'>OPEN ESSENTIAL</h2>\
                    <p style='color:#a3a3a3'>Authorization received. You can close this tab and return to Open Essential.</p>\
                    </body></html>";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
                return Ok(format!("http://127.0.0.1:{port}{target}"));
            }

            let not_found = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = socket.write_all(not_found.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    })
    .await;

    match accept {
        Ok(res) => res,
        Err(_) => Err(McpError::OAuth(
            "timed out waiting for browser authorization".to_owned(),
        )),
    }
}

/// Best-effort launch of the system default browser for `url`.
pub fn open_browser_best_effort(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();

    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();

    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

fn truncate_error(body: &str) -> String {
    let clean = body.trim();
    if clean.chars().count() > 200 {
        // Char-boundary-safe: `&clean[..200]` panics on multi-byte UTF-8.
        let head: String = clean.chars().take(200).collect();
        format!("{head}...")
    } else {
        clean.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_s256_matches_rfc7636_test_vector() {
        // RFC 7636 Appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_s256_challenge(verifier), expected);
    }

    #[test]
    fn generated_verifier_meets_rfc7636_length_and_charset() {
        let v = generate_pkce_verifier();
        assert_eq!(v.len(), 64);
        assert!(
            v.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
    }

    #[test]
    fn resource_metadata_url_resolves_default_and_custom_paths() {
        assert_eq!(
            resource_metadata_url(DEFAULT_MCP_ENDPOINT).unwrap(),
            DEFAULT_RESOURCE_METADATA_URL
        );
        assert_eq!(
            resource_metadata_url("https://example.com/custom/mcp").unwrap(),
            "https://example.com/.well-known/oauth-protected-resource/custom/mcp"
        );
    }

    #[test]
    fn parse_callback_validates_state_and_issuer() {
        let url = "http://127.0.0.1:49152/callback?code=abc123&state=st1&iss=https%3A%2F%2Fmcp.nothing.tech";
        assert_eq!(
            parse_callback_input(url, "st1", "https://mcp.nothing.tech").unwrap(),
            "abc123"
        );
        assert!(parse_callback_input(url, "wrong", "https://mcp.nothing.tech").is_err());
        assert!(parse_callback_input(url, "st1", "https://evil.example").is_err());
        assert_eq!(
            parse_callback_input("raw-code-value", "st1", "https://mcp.nothing.tech").unwrap(),
            "raw-code-value"
        );
        assert!(
            parse_callback_input(
                "http://127.0.0.1/callback?error=access_denied",
                "st1",
                "https://mcp.nothing.tech"
            )
            .is_err()
        );
    }

    #[test]
    fn pending_flow_debug_redacts_verifier() {
        let flow = PendingOAuthFlow {
            endpoint: DEFAULT_MCP_ENDPOINT.to_owned(),
            issuer: "https://mcp.nothing.tech".to_owned(),
            token_endpoint: "https://mcp.nothing.tech/oauth2/token".to_owned(),
            revocation_endpoint: None,
            client_id: "mcpc-1".to_owned(),
            redirect_uri: MANUAL_REDIRECT_URI.to_owned(),
            code_verifier: "secret-pkce-verifier".to_owned(),
            state: "st-1".to_owned(),
            auth_url: "https://mcp.nothing.tech/oauth2/authorize".to_owned(),
        };
        let rendered = format!("{flow:?}");
        assert!(!rendered.contains("secret-pkce-verifier"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn parse_callback_requires_state_parameter() {
        let err = parse_callback_input(
            "http://127.0.0.1:49152/callback?code=abc123",
            "st1",
            "https://mcp.nothing.tech",
        )
        .expect_err("callback without a state parameter must be rejected");
        assert!(matches!(&err, McpError::OAuth(msg) if msg.contains("state missing or mismatch")));
        assert!(
            parse_callback_input("code=abc123&state=st2", "st1", "https://mcp.nothing.tech")
                .is_err()
        );
        assert_eq!(
            parse_callback_input(
                "http://127.0.0.1:49152/callback?code=abc123&state=st1",
                "st1",
                "https://mcp.nothing.tech",
            )
            .unwrap(),
            "abc123"
        );
    }

    #[test]
    fn truncate_error_is_utf8_char_boundary_safe() {
        // 300 three-byte chars: byte slicing at index 200 would panic in the
        // middle of a multi-byte char.
        let wide = "あ".repeat(300);
        let truncated = truncate_error(&wide);
        assert_eq!(truncated.chars().count(), 203);
        assert!(truncated.ends_with("..."));
        assert_eq!(truncated.len(), 603);
        assert_eq!(truncate_error("short body"), "short body");
        assert_eq!(truncate_error("  padded  "), "padded");
    }
}
