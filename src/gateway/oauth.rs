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
    session: AuthorizationSession,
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
            let c = OAuthClientConfig::new(def.config.oauth_client_id.clone(), String::new()).with_client_secret(def.secrets.oauth_client_secret.clone());
            m.configure_client(c)?;
        }
        Ok(m)
    }

    /// Starts a sign-in and returns the address to open in the browser.
    pub async fn begin(&self, def: &ServerDef, s: &Settings, redirect_uri: &str, user_id: &str) -> Result<String> {
        let mut m = self.base(def, s).await?;
        let meta = m.resolve_metadata().await.context("the server's OAuth details could not be read")?;
        m.set_metadata(meta.metadata);
        let mut req = AuthorizationRequest::new(redirect_uri).with_client_name("HKMCP Hub").with_application_type("web");
        req = if def.config.oauth_scopes.is_empty() { req.with_initial_scope_selection() } else { req.with_scopes(def.config.oauth_scopes.clone()) };
        if !def.config.oauth_client_id.is_empty() {
            req = req.with_preregistered_client(def.config.oauth_client_id.clone());
            if !def.secrets.oauth_client_secret.is_empty() {
                req = req.with_client_secret(def.secrets.oauth_client_secret.clone());
            }
        }
        let session = AuthorizationSession::new(m, req).await.map_err(|(_, e)| Error::from(e))?;
        let url = session.get_authorization_url().to_string();
        let state =
            url::Url::parse(&url)?.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).context("the authorization address has no state")?;
        self.pending.insert(state, Arc::new(Pending { server_id: def.id.clone(), user_id: user_id.into(), session })).await;
        Ok(url)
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
