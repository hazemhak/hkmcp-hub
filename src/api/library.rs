//! The services library: online services with an official MCP server that people connect by signing in.
use super::*;
use crate::gateway::{
    config::{Kind, Secrets, ServerConfig},
    store::{self, NewServer},
};
use axum::extract::Path;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

/// Marks servers that came from the library in `servers.registry_id`.
pub(super) const SOURCE: &str = "library";

pub(super) fn routes(a: &mut Api) {
    a.tag = "library";
    a.get("/library", VIEWER, "Services that connect by signing in", list);
    a.post::<Connect, _, _>("/library/{id}/connect", ADMIN, "library.connect", "Add a service, or `other` for any address, and start its sign-in", connect);
    a.write::<Choice, _, _>(Method::PUT, "/library/accounts/{id}", ADMIN, "library.services", "Change the services of a combined account", choose);
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    /// The day the entries were last compared with the providers' documents.
    checked: String,
    categories: Vec<String>,
    setups: BTreeMap<String, Setup>,
    services: Vec<Service>,
}
#[derive(Serialize, Deserialize)]
struct Text<T> {
    en: T,
    ar: T,
}
/// How to get a client ID from a provider that does not let apps register themselves.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    name: String,
    url: String,
    steps: Text<Vec<String>>,
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
enum Registration {
    /// The hub registers itself.
    Auto,
    /// The person creates an app at the provider and enters its client ID and secret.
    OwnApp,
    /// The client ID is the hub's own address, as Home Assistant wants it.
    ClientUrl,
    /// The provider refuses apps that are not on its list.
    Closed,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    label: String,
    url: String,
}
/// One of the services that a combined entry offers behind a single sign-in.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    /// Another entry of the library, whose address and permissions are used.
    id: String,
    /// Stands in front of its tools.
    short: String,
    /// What Google Cloud calls the APIs that must be on.
    apis: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Service {
    id: String,
    name: String,
    category: String,
    /// Empty when the service only runs at the person's own address.
    url: String,
    docs: String,
    description: Text<String>,
    registration: Registration,
    #[serde(default)]
    setup: Option<String>,
    #[serde(default)]
    scopes: Vec<String>,
    /// Services that this entry combines. It has no address of its own then.
    #[serde(default)]
    combines: Vec<Part>,
    /// Regions, or a read-only address. The first one is the default.
    #[serde(default)]
    variants: Vec<Variant>,
    /// An example address, for services that people also run themselves.
    #[serde(default)]
    own_address: Option<String>,
    /// Usually found on the home network.
    #[serde(default)]
    lan: bool,
    #[serde(default)]
    note: Option<Text<String>>,
    /// The provider's documents do not say whether every app may register.
    #[serde(default)]
    unconfirmed: bool,
    /// The provider checks return addresses against its own list.
    #[serde(default)]
    allowlist: bool,
    /// The provider wants the login to return to an https address.
    #[serde(default)]
    needs_https: bool,
    /// The provider only accepts a return to localhost.
    #[serde(default)]
    paste_only: bool,
}

static LIBRARY: LazyLock<Library> = LazyLock::new(|| serde_json::from_str(include_str!("../library.json")).expect("checked by a test"));

/// What Google Cloud calls the APIs behind a Google service's address, separated by commas.
pub(crate) fn google_apis(url: &str) -> Option<String> {
    let service = LIBRARY.services.iter().find(|s| s.url == url)?;
    LIBRARY.services.iter().flat_map(|s| &s.combines).find(|p| p.id == service.id).map(|p| p.apis.join(","))
}

/// Any other server with a login, at an address the person enters. It is not part of the list.
static OTHER: LazyLock<Service> = LazyLock::new(|| Service {
    id: "other".into(),
    name: "the service".into(),
    category: String::new(),
    url: String::new(),
    docs: String::new(),
    description: Text { en: String::new(), ar: String::new() },
    registration: Registration::Auto,
    setup: None,
    scopes: vec![],
    combines: vec![],
    variants: vec![],
    own_address: Some(String::new()),
    lan: false,
    note: None,
    unconfirmed: false,
    allowlist: false,
    needs_https: false,
    paste_only: false,
});

/// The provider at this address only lets the login return to localhost.
pub(super) fn paste_only(url: &str) -> bool {
    LIBRARY.services.iter().any(|s| s.paste_only && (s.url == url || s.variants.iter().any(|v| v.url == url)))
}

/// Client IDs that were already entered, by setup. One Google client serves every Google service.
fn saved_clients(c: &Ctx) -> BTreeMap<&'static str, (String, String)> {
    let table = c.hub.gateway.table.load();
    let mut out = BTreeMap::new();
    for e in table.servers.values() {
        let d = &e.up.def;
        if d.config.oauth_client_id.is_empty() || d.secrets.oauth_client_secret.is_empty() {
            continue;
        }
        // Matched by address, so a client never goes to another provider.
        let service = LIBRARY.services.iter().find(|s| s.registration == Registration::OwnApp && s.url == d.config.url);
        if let Some(setup) = service.and_then(|s| s.setup.as_deref()) {
            out.insert(setup, (d.config.oauth_client_id.clone(), d.secrets.oauth_client_secret.clone()));
        }
    }
    out
}

async fn list(c: Ctx) -> ApiResult<Json<Value>> {
    let mut v = serde_json::to_value(&*LIBRARY)?;
    let ways = servers::Ways::new(&c);
    v["sign_in"] = json!({"direct": ways.direct, "pasted": ways.pasted, "paste": ways.paste, "https": ways.https});
    v["saved_clients"] = if c.admin() { json!(saved_clients(&c).into_keys().collect::<Vec<_>>()) } else { json!([]) };
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Connect {
    /// What to call this account. Needed to tell two accounts of one service apart.
    name: String,
    /// One of the service's addresses, or your own for services you run yourself.
    url: Option<String>,
    /// For an entry that combines services: the ones to use, by id.
    #[serde(default)]
    services: Vec<String>,
    /// Your own address is on the local network.
    #[serde(default)]
    allow_lan: bool,
    /// For services that need your own app. Empty uses the one saved for this provider.
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    /// Return to localhost and paste the address. The hub decides when missing.
    paste: Option<bool>,
}

/// The addresses by short name and the permissions of the chosen services.
fn combine(s: &Service, chosen: &[String]) -> ApiResult<(BTreeMap<String, String>, Vec<String>)> {
    let (mut services, mut scopes) = (BTreeMap::new(), BTreeSet::new());
    for id in chosen {
        let part = s.combines.iter().find(|p| p.id == *id).ok_or_else(|| ApiError::bad(format!("{} has no service \"{id}\"", s.name)))?;
        let x = LIBRARY.services.iter().find(|x| x.id == *id).ok_or_else(|| ApiError::not_found("Service"))?;
        services.insert(part.short.clone(), x.url.clone());
        scopes.extend(x.scopes.iter().cloned());
    }
    if services.is_empty() {
        return Err(ApiError::bad("Choose at least one service"));
    }
    Ok((services, scopes.into_iter().collect()))
}

#[derive(Deserialize, JsonSchema)]
struct Choice {
    /// The services to use, by id. It replaces the earlier choice.
    services: Vec<String>,
}
/// Changes what a combined account offers. Services that need more permissions than were given start a new sign-in.
async fn choose(c: Ctx, Path(id): Path<String>, Body(b): Body<Choice>) -> ApiResult<Response> {
    let e = c.hub.gateway.server(&id).ok_or_else(|| ApiError::not_found("Server"))?;
    let (source, name, signed_in): (Option<String>, Option<String>, bool) =
        sqlx::query_as("SELECT registry_id,registry_name,oauth IS NOT NULL FROM servers WHERE id=?").bind(&id).fetch_one(&c.hub.db).await?;
    let s = LIBRARY.services.iter().find(|s| source.as_deref() == Some(SOURCE) && name.as_ref() == Some(&s.id) && !s.combines.is_empty());
    let s = s.ok_or_else(|| ApiError::bad("This server does not combine services"))?;
    let d = &e.up.def;
    let (services, scopes) = combine(s, &b.services)?;
    // What was given before stays noted, so taking a service away and adding it back needs no new sign-in.
    let mut all: BTreeSet<String> = d.config.oauth_scopes.iter().cloned().collect();
    let more = scopes.iter().any(|x| !all.contains(x));
    all.extend(scopes);
    let config = ServerConfig { services, oauth_scopes: all.into_iter().collect(), ..d.config.clone() };
    let label = format!("{}: {}", d.name, config.services.keys().cloned().collect::<Vec<_>>().join(", "));
    store::update(&c.hub, &id, d.kind, &config, &d.secrets, None, &c.user.username).await?;
    c.hub.gateway.reload().await?;
    let v = if more || !signed_in { servers::begin(&c, &id, None, true).await? } else { json!({"url": null, "paste": false}) };
    Ok(audited(label, v))
}

async fn connect(c: Ctx, Path(id): Path<String>, Body(b): Body<Connect>) -> ApiResult<Response> {
    let s = LIBRARY.services.iter().chain([&*OTHER]).find(|s| s.id == id).ok_or_else(|| ApiError::not_found("Service"))?;
    if s.registration == Registration::Closed {
        return Err(ApiError::bad(format!("{} does not let this hub sign in", s.name)));
    }
    let (services, combined) = if s.combines.is_empty() { Default::default() } else { combine(s, &b.services)? };
    let asked = b.url.as_deref().map(str::trim).filter(|u| !u.is_empty());
    let first = s.variants.first().map_or(s.url.as_str(), |v| v.url.as_str());
    // A combined account signs in for the first of its services, and the permissions of all of them.
    let url = services.values().next().map_or(asked.unwrap_or(first), String::as_str).to_string();
    let known = !services.is_empty() || url == s.url || s.variants.iter().any(|v| v.url == url);
    if url.is_empty() || !(known || s.own_address.is_some()) {
        return Err(ApiError::bad(format!("Enter the address of {}", s.name)));
    }
    let ways = servers::Ways::new(&c);
    let paste = s.paste_only || b.paste.unwrap_or(ways.paste);
    if s.needs_https && (paste || !ways.https) {
        return Err(ApiError::bad(format!("{} only signs in to hubs with a domain name and https", s.name)));
    }

    let (mut client_id, mut client_secret) = (b.client_id.trim().to_string(), b.client_secret.trim().to_string());
    match s.registration {
        Registration::OwnApp if client_id.is_empty() => {
            let saved = s.setup.as_deref().and_then(|k| saved_clients(&c).remove(k));
            (client_id, client_secret) = saved.ok_or_else(|| ApiError::bad("Enter the client ID and the client secret"))?;
        }
        Registration::ClientUrl => {
            let back = url::Url::parse(if paste { &ways.pasted } else { &ways.direct }).map_err(ApiError::internal)?;
            (client_id, client_secret) = (back.origin().ascii_serialization(), String::new());
        }
        _ => {}
    }
    let new = NewServer {
        name: b.name,
        slug: None,
        description: s.description.en.clone(),
        kind: Kind::Http,
        config: ServerConfig {
            url,
            oauth: true,
            oauth_client_id: client_id,
            oauth_scopes: if services.is_empty() { s.scopes.clone() } else { combined },
            services,
            allow_lan: b.allow_lan && !known,
            ..Default::default()
        },
        secrets: Secrets { oauth_client_secret: client_secret, ..Default::default() },
        enabled: true,
        source: Some((SOURCE.into(), s.id.clone(), String::new())),
        approved_by: c.user.username.clone(),
    };
    let label = format!("{} ({})", new.name, new.config.url);
    let server = store::insert(&c.hub, new).await?;
    c.hub.gateway.reload().await?;
    match servers::begin(&c, &server, Some(paste), true).await {
        Ok(mut v) => {
            v["id"] = json!(server);
            Ok(audited(label, v))
        }
        Err(e) => {
            // Nothing was connected, so nothing stays behind.
            sqlx::query("DELETE FROM servers WHERE id=?").bind(&server).execute(&c.hub.db).await?;
            c.hub.gateway.reload().await?;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_complete() {
        let l = &*LIBRARY;
        let ids: BTreeSet<_> = l.services.iter().map(|s| &s.id).collect();
        assert_eq!(ids.len(), l.services.len());
        assert!(!ids.contains(&OTHER.id));
        for s in &l.services {
            let id = &s.id;
            assert!(l.categories.contains(&s.category), "{id}");
            assert_eq!(s.registration == Registration::OwnApp, s.setup.is_some(), "{id}");
            assert!(s.setup.as_ref().is_none_or(|k| l.setups.contains_key(k)), "{id}");
            assert!(!s.url.is_empty() || s.own_address.is_some() || !s.combines.is_empty(), "{id}");
            for p in &s.combines {
                let x = l.services.iter().find(|x| x.id == p.id).unwrap();
                assert_eq!((x.registration, &x.setup), (s.registration, &s.setup), "{id}: {}", p.id);
                assert!(x.combines.is_empty() && p.short.chars().all(|c| c.is_ascii_lowercase()) && !p.apis.is_empty(), "{id}: {}", p.id);
            }
            for u in s.variants.iter().map(|v| &v.url).chain([&s.url, &s.docs]).filter(|u| !u.is_empty()) {
                assert!(u.starts_with("https://") && url::Url::parse(u).is_ok(), "{id}: {u}");
            }
            assert!(!s.description.en.is_empty() && !s.description.ar.is_empty(), "{id}");
        }
        for (k, s) in &l.setups {
            assert!(l.services.iter().any(|x| x.setup.as_ref() == Some(k)), "{k}");
            assert_eq!(s.steps.en.len(), s.steps.ar.len(), "{k}");
        }
        for c in &l.categories {
            assert!(l.services.iter().any(|s| s.category == *c), "{c}");
        }
    }
}
