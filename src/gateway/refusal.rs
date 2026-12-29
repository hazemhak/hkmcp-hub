//! Turns what an MCP server answers when it refuses a request into words that fit on a page.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// How rmcp begins the report of an HTTP error. The status and the body follow.
const ANSWER: &str = "unexpected server response: HTTP ";
const LONGEST: usize = 400;
const ENABLE: &str = "https://console.cloud.google.com/flows/enableapi?apiid=";

static TRANSPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Transport send error: Transport \[[^\]]*\] error: ").unwrap());
static APIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(enableapi\?apiid=)([a-z0-9.,-]+)").unwrap());

/// The server knows who asks and says no.
pub fn is_refusal(e: &str) -> bool {
    e.split_once(ANSWER).is_some_and(|(_, a)| a.starts_with("403") || a.starts_with("401"))
}

/// The reason in an answer. A result that is not an error, such as a list of tools, says nothing.
fn reason(body: &str) -> Option<String> {
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        // Cut off, or not JSON at all.
        Err(_) if body.starts_with(['{', '[', '<']) => return None,
        Err(_) => return Some(body.trim().to_string()).filter(|b| !b.is_empty()),
    };
    let text = match v["result"]["isError"].as_bool() {
        Some(true) => v["result"]["content"][0]["text"].as_str(),
        _ => v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()),
    };
    text.map(Into::into)
}

fn cut(s: &str) -> String {
    if s.chars().count() <= LONGEST { s.into() } else { s.chars().take(LONGEST).chain(['…']).collect() }
}

/// `url` and `client_id` are the server's address and the OAuth client the hub uses there.
pub fn explain(e: &str, url: &str, client_id: &str) -> String {
    let Some((_, answer)) = e.split_once(ANSWER) else {
        return cut(&TRANSPORT.replace(e, ""));
    };
    let (status, body) = answer.split_once(": ").unwrap_or((answer, ""));
    let status = cut(status);
    let refused = is_refusal(e);
    match (reason(body), refused) {
        (Some(why), true) => format!("the server refused this account ({status}): {}", cut(&why)),
        (Some(why), false) => format!("the server answered {status}: {}", cut(&why)),
        (None, false) => format!("the server answered {status}"),
        (None, true) => match crate::api::library::google_apis(url) {
            Some(apis) => {
                // The number in front of a Google client ID is its project.
                let project = client_id.split('-').next().filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
                let project = project.map(|p| format!("&project={p}")).unwrap_or_default();
                format!(
                    "Google refused ({status}). Turn the service on in your Google Cloud project: {ENABLE}{apis}{project} \
                     If it is on already, sign in again and allow every permission."
                )
            }
            None => format!("the server refused this account ({status})"),
        },
    }
}

/// Joins the errors of a combined server's parts and says the same thing only once.
pub fn sum_up<'a>(errors: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut groups: Vec<(String, Vec<&str>, Vec<String>)> = vec![];
    for (name, e) in errors {
        let apis = APIS.captures(e).map(|c| c[2].to_string());
        let same = APIS.replace(e, "$1").into_owned();
        match groups.iter_mut().find(|g| g.0 == same) {
            Some(g) => {
                g.1.push(name);
                g.2.extend(apis);
            }
            None => groups.push((same, vec![name], apis.into_iter().collect())),
        }
    }
    let one = |(e, names, apis): (String, Vec<&str>, Vec<String>)| {
        let e = e.replacen("enableapi?apiid=", &format!("enableapi?apiid={}", apis.join(",")), 1);
        format!("{}: {e}", names.join(", "))
    };
    groups.into_iter().map(one).collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str =
        "Transport send error: Transport [rmcp::transport::worker::WorkerTransport<a<b>>] error: unexpected server response: HTTP 403 Forbidden: ";

    #[test]
    fn google_without_a_reason() {
        let list = format!("{HEAD}{{\"id\":11,\"jsonrpc\":\"2.0\",\"result\":{{\"tools\":[{}", "x".repeat(60_000));
        let of = |s: &str| explain(&list, &format!("https://{s}mcp.googleapis.com/mcp/v1"), "123456-abc.apps.googleusercontent.com");
        let (mail, tasks) = (of("gmail"), of("tasks"));
        assert!(mail.contains("enableapi?apiid=gmailmcp.googleapis.com,gmail.googleapis.com&project=123456 "), "{mail}");
        let all = sum_up([("gmail", mail.as_str()), ("plain", "no answer"), ("tasks", tasks.as_str())].into_iter());
        assert!(all.starts_with("gmail, tasks: Google refused (403 Forbidden). Turn"), "{all}");
        assert!(all.contains("?apiid=gmailmcp.googleapis.com,gmail.googleapis.com,tasksmcp.googleapis.com&project=123456 "), "{all}");
        assert!(all.ends_with("; plain: no answer"), "{all}");
        assert!(!explain(&list, "https://gmailmcp.googleapis.com/mcp/v1", "test").contains("project="));
    }

    #[test]
    fn reasons_and_lengths() {
        let say = |body: &str| explain(&format!("{HEAD}{body}"), "https://gmailmcp.googleapis.com/mcp/v1", "");
        let why = say(r#"{"id":1,"result":{"content":[{"type":"text","text":"Gmail API has not been used"}],"isError":true}}"#);
        assert_eq!(why, "the server refused this account (403 Forbidden): Gmail API has not been used");
        assert!(say(r#"{"error":{"message":"no access"}}"#).ends_with(": no access"));
        assert!(say(&"long ".repeat(1000)).chars().count() < 500);
        assert_eq!(explain("unexpected server response: HTTP 500 Internal Server Error: <html>", "", ""), "the server answered 500 Internal Server Error");
        assert_eq!(explain("Transport send error: Transport [a<b>] error: broken pipe", "", ""), "broken pipe");
        assert_eq!(explain("no answer within 30 s", "", ""), "no answer within 30 s");
    }
}
