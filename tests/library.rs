//! The services library: connecting a service through its login page.
mod common;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};

/// GitLab can run at your own address, so the mock can stand in for it.
fn gitlab(port: u16, more: Value) -> Value {
    let mut v = json!({"name": "Work", "url": format!("http://127.0.0.1:{port}/mcp"), "allow_lan": true});
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    v
}
/// Opens the login page, which agrees at once, and returns where it sends the browser.
async fn agree(url: &str) -> String {
    let r = client().get(url).send().await.unwrap();
    r.headers()["location"].to_str().unwrap().to_string()
}
async fn servers(hub: &TestHub) -> usize {
    hub.admin.get("/servers").await.as_array().unwrap().len()
}

#[tokio::test]
async fn login_returns_to_the_hub() {
    let hub = TestHub::new().await;
    let (_mock, port) = mock_http("--login", &[("MOCK_TOKEN_SECS", "2")]);
    let r = hub.admin.post("/library/gitlab/connect", gitlab(port, json!({}))).await;
    assert_eq!(r["paste"], false);
    let id = r["id"].as_str().unwrap();
    assert_eq!(hub.admin.get(&format!("/servers/{id}")).await["signed_in"], false);

    let back = agree(r["url"].as_str().unwrap()).await;
    assert!(back.starts_with(&format!("{}/api/v1/oauth/callback?", hub.base())), "{back}");
    let done = hub.admin.http.get(&back).send().await.unwrap();
    assert_eq!(done.headers()["location"], format!("/library?signed_in={id}").as_str());
    hub.admin.post(&format!("/servers/{id}/refresh"), json!({})).await;
    let s = hub.admin.get(&format!("/servers/{id}")).await;
    assert_eq!((&s["signed_in"], &s["registry_id"], &s["registry_name"]), (&json!(true), &json!("library"), &json!("gitlab")));
    assert!(s["tools"].as_u64().unwrap() > 5);

    // The access ends after two seconds. The provider sends no second refresh token, so the first must be kept.
    let key = hub.key(json!({"name": "k"})).await;
    let c = hub.mcp("", &key).await;
    for i in 0..3 {
        assert_eq!(say(&c, "work__echo", json!({"text": format!("{i}")})).await, format!("{i}"));
        tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
    }
}

#[tokio::test]
async fn login_finishes_with_a_pasted_address() {
    let hub = TestHub::new().await;
    let (_mock, port) = mock_http("--login", &[]);
    // Without the paste way, the provider refuses a hub that is reached at a home address.
    let at_home = hub.admin.http.get(format!("{}/api/v1/library", hub.base())).header("host", "192.168.1.21:8030").send().await.unwrap();
    let v: Value = serde_json::from_str(&at_home.text().await.unwrap()).unwrap();
    assert_eq!((&v["sign_in"]["paste"], &v["sign_in"]["direct"]), (&json!(true), &json!("http://192.168.1.21:8030/api/v1/oauth/callback")));

    let r = hub.admin.post("/library/gitlab/connect", gitlab(port, json!({"paste": true}))).await;
    let back = agree(r["url"].as_str().unwrap()).await;
    assert!(back.starts_with("http://localhost:"), "{back}");

    let finish = async |u: &User, url: &str| u.call(Method::POST, "/oauth/finish", Some(json!({"url": url}))).await;
    assert_eq!(finish(&hub.admin, "http://localhost/other?code=1&state=2").await.0, 400);
    assert_eq!(finish(&hub.admin, "http://localhost:8030/api/v1/oauth/callback?code=1&state=2").await.0, 502);
    // Another administrator cannot finish it, and trying does not spoil it.
    let (_, other) = hub.user("other", "admin").await;
    assert_eq!(finish(&other, &back).await.0, 502);
    let (_, viewer) = hub.user("viewer", "viewer").await;
    assert_eq!(finish(&viewer, &back).await.0, 403);

    let (status, v) = finish(&hub.admin, &format!("  {back}\n")).await;
    assert_eq!((status.as_u16(), &v["id"]), (200, &r["id"]), "{v}");
    let id = r["id"].as_str().unwrap();
    assert!(hub.admin.post(&format!("/servers/{id}/refresh"), json!({})).await["tools"].as_u64().unwrap() > 5);
    assert_eq!(finish(&hub.admin, &back).await.0, 502, "a sign-in works once");

    // A server that is already there can sign in again, and it stays one server.
    let again = hub.admin.post(&format!("/servers/{id}/oauth?paste=true"), json!({})).await;
    let back = agree(again["url"].as_str().unwrap()).await;
    assert_eq!(finish(&hub.admin, &back).await.0, 200);
    assert_eq!(servers(&hub).await, 1);

    // A service that is not in the list connects the same way.
    let r = hub.admin.post("/library/other/connect", gitlab(port, json!({"name": "Mine", "paste": true}))).await;
    assert_eq!(finish(&hub.admin, &agree(r["url"].as_str().unwrap()).await).await.0, 200);
}

#[tokio::test]
async fn refusals_leave_nothing_behind() {
    let hub = TestHub::new().await;
    let (_mock, port) = mock_http("--login", &[("MOCK_REFUSE", "1")]);
    let connect = async |id: &str, body: Value| hub.admin.call(Method::POST, &format!("/library/{id}/connect"), Some(body)).await;
    let (status, v) = connect("gitlab", gitlab(port, json!({}))).await;
    assert_eq!(status, 502, "{v}");
    for (id, body, why) in [
        ("figma", json!({"name": "a"}), "does not let"),
        ("vercel", json!({"name": "a"}), "https"),
        ("gmail", json!({"name": "a"}), "client ID"),
        ("google", json!({"name": "a"}), "at least one"),
        ("google", json!({"name": "a", "services": ["notion"]}), "no service"),
        ("google", json!({"name": "a", "services": ["gmail"]}), "client ID"),
        ("home-assistant", json!({"name": "a"}), "address"),
        ("other", json!({"name": "a"}), "address"),
        // Only services that people run themselves take another address.
        ("notion", json!({"name": "a", "url": "https://example.com/mcp"}), "address"),
    ] {
        let (status, v) = connect(id, body).await;
        assert_eq!(status, 400, "{id}: {v}");
        assert!(v["error"]["message"].as_str().unwrap().contains(why), "{id}: {v}");
    }
    assert_eq!(connect("nothing", json!({"name": "a"})).await.0, 404);
    let (_, op) = hub.user("op", "operator").await;
    assert_eq!(op.call(Method::POST, "/library/notion/connect", Some(json!({"name": "a"}))).await.0, 403);
    assert_eq!(servers(&hub).await, 0);
    assert_eq!(client().get(format!("{}/oauth/client.json", hub.base())).send().await.unwrap().status(), 404);
}

/// Several servers behind one sign-in, as the Google entry uses them.
#[tokio::test]
async fn combined_services_share_one_login() {
    let hub = TestHub::new().await;
    let (_mock, port) = mock_http("--login", &[]);
    let (other, open) = mock_http("--http", &[]);
    let (mail, plain) = (format!("http://127.0.0.1:{port}/mcp"), format!("http://127.0.0.1:{open}/mcp"));
    let config = |services: Value| json!({"name": "Suite", "kind": "http", "config": {"url": mail, "services": services, "oauth": true, "allow_lan": true}});
    let (status, v) = hub.admin.call(Method::POST, "/servers", Some(config(json!({"Bad_name": mail})))).await;
    assert_eq!(status, 400, "{v}");
    let id = hub.admin.post("/servers", config(json!({"mail": mail, "files": mail, "plain": plain}))).await["id"].as_str().unwrap().to_string();
    let url = hub.admin.post(&format!("/servers/{id}/oauth"), json!({})).await;
    hub.admin.http.get(agree(url["url"].as_str().unwrap()).await).send().await.unwrap();
    let refresh = async || hub.admin.call(Method::POST, &format!("/servers/{id}/refresh"), Some(json!({}))).await.1;
    assert_eq!(refresh().await["tools"], 39);

    let key = hub.key(json!({"name": "k"})).await;
    let c = hub.mcp("", &key).await;
    for part in ["mail", "files", "plain"] {
        assert_eq!(say(&c, &format!("suite__{part}_echo"), json!({"text": part})).await, part);
    }
    let file = hub.admin.get("/servers/export").await["file"]["mcpServers"].clone();
    assert_eq!((&file["suite-mail"]["url"], &file["suite-plain"]["url"]), (&json!(mail), &json!(plain)));

    // One that stops does not take the others along, and its tools stay known.
    drop(other);
    assert!(say(&c, "suite__plain_echo", json!({"text": "x"})).await != "x");
    refresh().await;
    let s = hub.admin.get(&format!("/servers/{id}")).await;
    assert_eq!((&s["status"]["state"], &s["tools"]), (&json!("online"), &json!(39)), "{}", s["status"]);
    assert!(s["status"]["error"].as_str().unwrap().starts_with("plain: "), "{}", s["status"]);
    assert_eq!(say(&c, "suite__mail_echo", json!({"text": "still"})).await, "still");
    // Taken out, its tools go.
    let mut less = config(json!({"mail": mail}));
    less["slug"] = json!("suite");
    let (status, v) = hub.admin.call(Method::PUT, &format!("/servers/{id}"), Some(less)).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(refresh().await["tools"], 13);
}

/// A client ID and secret of one's own, as Google wants them: signing in, using the tools, and renewing the access.
#[tokio::test]
async fn own_client_works_after_the_login() {
    let hub = TestHub::new().await;
    let (_mock, port) = mock_http("--login", &[("MOCK_SECRET", "s3cret"), ("MOCK_TOKEN_SECS", "2")]);
    let client = json!({"client_id": "own-app", "client_secret": "s3cret"});
    let one = hub.admin.post("/library/gitlab/connect", gitlab(port, client)).await;
    let at = format!("http://127.0.0.1:{port}/mcp");
    let config = json!({"url": at, "services": {"mail": at, "files": at}, "oauth": true, "oauth_client_id": "own-app", "allow_lan": true});
    let suite = json!({"name": "Suite", "kind": "http", "config": config, "secrets": {"oauth_client_secret": "s3cret"}});
    let id = hub.admin.post("/servers", suite).await["id"].as_str().unwrap().to_string();
    let two = hub.admin.post(&format!("/servers/{id}/oauth"), json!({})).await;
    for (id, url) in [(one["id"].as_str().unwrap(), &one["url"]), (&id, &two["url"])] {
        hub.admin.http.get(agree(url.as_str().unwrap()).await).send().await.unwrap();
        let (status, v) = hub.admin.call(Method::POST, &format!("/servers/{id}/refresh"), Some(json!({}))).await;
        assert_eq!(status, 200, "{v}");
        let s = hub.admin.get(&format!("/servers/{id}")).await;
        assert_eq!((&s["status"]["state"], &s["status"]["error"]), (&json!("online"), &Value::Null), "{s}");
    }
    let key = hub.key(json!({"name": "k"})).await;
    let c = hub.mcp("", &key).await;
    for i in 0..3 {
        for tool in ["work__echo", "suite__mail_echo", "suite__files_echo"] {
            assert_eq!(say(&c, tool, json!({"text": format!("{i}")})).await, format!("{i}"), "{tool}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
    }
}

/// Google sends its public list of tools even when it refuses the account.
#[tokio::test]
async fn a_refused_account_is_explained_briefly() {
    let hub = TestHub::new().await;
    let (_mock, port) = mock_http("--login", &[("MOCK_CLOSED", "1")]);
    let at = format!("http://127.0.0.1:{port}/mcp");
    let suite = json!({"name": "Suite", "kind": "http", "config": {"url": at, "services": {"mail": at, "files": at}, "oauth": true, "allow_lan": true}});
    let id = hub.admin.post("/servers", suite).await["id"].as_str().unwrap().to_string();
    let url = hub.admin.post(&format!("/servers/{id}/oauth"), json!({})).await;
    hub.admin.http.get(agree(url["url"].as_str().unwrap()).await).send().await.unwrap();
    let (status, v) = hub.admin.call(Method::POST, &format!("/servers/{id}/refresh"), Some(json!({}))).await;
    assert_eq!(status, 502, "{v}");
    assert!(v.to_string().len() < 400, "{v}");
    let s = hub.admin.get(&format!("/servers/{id}")).await;
    let error = "files, mail: the server refused this account (403 Forbidden)";
    assert_eq!((&s["status"]["state"], &s["status"]["error"]), (&json!("error"), &json!(error)), "{s}");
}

/// Goes as far as the login page of real providers, with a client that does not exist.
#[tokio::test]
#[ignore = "needs internet"]
async fn live_google_login_page() {
    let hub = TestHub::new().await;
    let google = json!({"name": "Gmail", "client_id": "test.apps.googleusercontent.com", "client_secret": "test", "paste": true});
    let r = hub.admin.post("/library/gmail/connect", google).await;
    let url = r["url"].as_str().unwrap();
    println!("{url}");
    assert!(url.starts_with("https://accounts.google.com/") && url.contains("access_type=offline") && url.contains("gmail.readonly"), "{url}");
    // The second Google service uses the client that is already there.
    let r = hub.admin.post("/library/google-calendar/connect", json!({"name": "Calendar", "paste": true})).await;
    assert!(r["url"].as_str().unwrap().contains("client_id=test.apps"));

    // One sign-in for several services asks for what all of them need.
    let r = hub.admin.post("/library/google/connect", json!({"name": "Google", "services": ["google-drive", "google-calendar"], "paste": true})).await;
    let (id, url) = (r["id"].as_str().unwrap(), r["url"].as_str().unwrap());
    assert!(url.contains("client_id=test.apps") && url.contains("drive.readonly") && url.contains("calendar.events") && !url.contains("gmail"), "{url}");
    let (status, r) = hub.admin.call(Method::PUT, &format!("/library/accounts/{id}"), Some(json!({"services": ["google-drive", "gmail"]}))).await;
    assert_eq!(status, 200, "{r}");
    assert!(r["url"].as_str().unwrap().contains("gmail.readonly"), "{r}");
    let services = hub.admin.get(&format!("/servers/{id}")).await["config"]["services"].clone();
    assert_eq!(services.as_object().unwrap().keys().collect::<Vec<_>>(), ["drive", "gmail"]);
}

/// Registers the hub at real providers and opens their login page, for both return addresses.
#[tokio::test]
#[ignore = "needs internet"]
async fn live_registration() {
    // The shared test client ignores the system's proxy.
    hkmcp_hub::net::tls::install_crypto();
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let hub = TestHub::new().await;
    for id in ["notion", "linear"] {
        for paste in [true, false] {
            let r = hub.admin.post(&format!("/library/{id}/connect"), json!({"name": id, "paste": paste})).await;
            let url = r["url"].as_str().unwrap();
            assert!(url.starts_with("https://") && url.contains("client_id="), "{url}");
            let page = http.get(url).send().await.unwrap();
            println!("{id} paste={paste}: {} {:?}", page.status(), page.headers().get("location"));
            assert!(page.status().is_success() || page.status().is_redirection(), "{id}");
        }
    }
}
