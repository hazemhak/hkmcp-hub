//! OAuth sign-in to remote MCP servers. Discovery, registration, PKCE and refresh come from rmcp.
use super::upstream::ServerDef;
use crate::{
    bail,
    crypto::MasterKey,
    error::anyhow_lite::{Context, Error, Result},
    settings::Settings,
};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession, CredentialStore, OAuthClientConfig, StoredCredentials,
};
use sqlx::SqlitePool;
use std::{sync::Arc, time::Duration};

pub struct UpstreamOAuth {
    db: SqlitePool,
    key: MasterKey,
    /// Sign-ins waiting for the browser to come back, by `state`.
    pending: moka::future::Cache<String, Arc<Pending>>,
}
struct Pending {
    server_id: String,
    user_id: String,
    library: bool,
    session: AuthorizationSession,
}
/// What a sign-in needs besides the server itself.
pub struct Start<'a> {
    pub redirect_uri: &'a str,
    pub user_id: &'a str,
    /// Started in the services library, which is where the browser returns to.
    pub library: bool,
    /// Address of the document that describes this hub to providers without open registration.
    pub client_document: Option<String>,
}

/// This computer over plain http, which providers accept as a return address.
pub fn is_loopback(u: &url::Url) -> bool {
    u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

struct DbStore {
    db: SqlitePool,
    key: MasterKey,
    server_id: String,
}
#[async_trait::async_trait]
impl CredentialStore for DbStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let row: Option<(Option<Vec<u8>>,)> =
            sqlx::query_as("SELECT oauth FROM servers WHERE id=?").bind(&self.server_id).fetch_optional(&self.db).await.map_err(store_err)?;
        let Some((Some(sealed),)) = row else { return Ok(None) };
        let plain = self.key.open(&format!("oauth:{}", self.server_id), &sealed).map_err(store_err)?;
        serde_json::from_slice(&plain).map(Some).map_err(store_err)
    }
    async fn save(&self, c: StoredCredentials) -> Result<(), AuthError> {
        let plain = serde_json::to_vec(&c).map_err(store_err)?;
        let sealed = self.key.seal(&format!("oauth:{}", self.server_id), &plain).map_err(store_err)?;
        sqlx::query("UPDATE servers SET oauth=? WHERE id=?").bind(sealed).bind(&self.server_id).execute(&self.db).await.map_err(store_err)?;
        Ok(())
    }
    async fn clear(&self) -> Result<(), AuthError> {
        sqlx::query("UPDATE servers SET oauth=NULL WHERE id=?").bind(&self.server_id).execute(&self.db).await.map_err(store_err)?;
        Ok(())
    }
}
fn store_err(e: impl std::fmt::Display) -> AuthError {
    AuthError::CredentialStoreError(e.to_string())
}

impl UpstreamOAuth {
    pub fn new(db: SqlitePool, key: MasterKey) -> Self {
        Self { db, key, pending: moka::future::Cache::builder().max_capacity(100).time_to_live(Duration::from_secs(600)).build() }
    }

    async fn base(&self, def: &ServerDef, s: &Settings) -> Result<AuthorizationManager> {
        let url = url::Url::parse(&super::config::expand(&def.config.url, &def.config, &def.secrets)?)?;
        let policy = super::policy(&def.config, s);
        policy.check_url_resolved(&url).await?;
        // rmcp filters the addresses its metadata names; private ones only pass for LAN servers.
        let mut m =
            if def.config.allow_lan { AuthorizationManager::new_allowing_private_addresses(url).await? } else { AuthorizationManager::new(url).await? };
        m.set_credential_store(DbStore { db: self.db.clone(), key: self.key.clone(), server_id: def.id.clone() });
        Ok(m)
    }

    /// A manager that holds this server's stored tokens and refreshes them.
    pub async fn manager(&self, def: &ServerDef, s: &Settings) -> Result<AuthorizationManager> {
        let mut m = self.base(def, s).await?;
        if !m.initialize_from_store().await? {
            bail!("sign in to {} first", def.name);
        }
        if !def.secrets.oauth_client_secret.is_empty() {
            // Renewing never sends the return address, but it must be a valid one.
            let c = OAuthClientConfig::new(def.config.oauth_client_id.clone(), "http://localhost/").with_client_secret(def.secrets.oauth_client_secret.clone());
            m.configure_client(c)?;
        }
        Ok(m)
    }

    /// Starts a sign-in and returns the address to open in the browser.
    pub async fn begin(&self, def: &ServerDef, s: &Settings, start: Start<'_>) -> Result<String> {
        let mut m = self.base(def, s).await?;
        let meta = m.resolve_metadata().await.context("the server's OAuth details could not be read")?;
        m.set_metadata(meta.metadata);
        let native = url::Url::parse(start.redirect_uri).is_ok_and(|u| is_loopback(&u));
        let mut req = AuthorizationRequest::new(start.redirect_uri).with_client_name("HKMCP Hub").with_application_type(if native { "native" } else { "web" });
        req = if def.config.oauth_scopes.is_empty() { req.with_initial_scope_selection() } else { req.with_scopes(def.config.oauth_scopes.clone()) };
        if !def.config.oauth_client_id.is_empty() {
            req = req.with_preregistered_client(def.config.oauth_client_id.clone());
            if !def.secrets.oauth_client_secret.is_empty() {
                req = req.with_client_secret(def.secrets.oauth_client_secret.clone());
            }
        }
        let session = match (AuthorizationSession::new(m, req.clone()).await, start.client_document) {
            (Ok(x), _) => x,
            // Refused by name. Some providers accept the same hub when it describes itself in a public document.
            (Err((m, AuthError::RegistrationFailed(_))), Some(document)) => {
                AuthorizationSession::new(m, req.with_client_metadata_url(document)).await.map_err(|(_, e)| Error::from(e))?
            }
            (Err((_, e)), _) => return Err(e.into()),
        };
        let mut url = url::Url::parse(session.get_authorization_url())?;
        // The dashboard opens this address, and the server at the other end chose it.
        if !matches!(url.scheme(), "https" | "http") {
            crate::bail!("the login address is not a web address");
        }
        if url.host_str() == Some("accounts.google.com") {
            // Without these Google gives access for one hour and nothing to renew it with.
            url.query_pairs_mut().append_pair("access_type", "offline").append_pair("prompt", "consent");
        }
        let state = url.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).context("the authorization address has no state")?;
        self.pending.insert(state, Arc::new(Pending { server_id: def.id.clone(), user_id: start.user_id.into(), library: start.library, session })).await;
        Ok(url.into())
    }

    /// Whether a waiting sign-in was started in the services library.
    pub async fn from_library(&self, state: &str) -> bool {
        self.pending.get(state).await.is_some_and(|p| p.library)
    }

    /// Finishes a sign-in. Only the user who started it can finish it.
    pub async fn finish(&self, callback_url: &str, state: &str, user_id: &str) -> Result<String> {
        let p = self.pending.get(state).await.context("this sign-in expired; start again")?;
        if p.user_id != user_id {
            bail!("this sign-in was started by another user");
        }
        self.pending.invalidate(state).await;
        p.session.handle_callback_url(callback_url).await?;
        Ok(p.server_id.clone())
    }
}
