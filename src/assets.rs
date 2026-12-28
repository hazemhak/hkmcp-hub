//! The dashboard, compiled into the executable.
use axum::{
    body::Body,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};

#[derive(rust_embed::RustEmbed)]
#[folder = "web/dist/"]
struct Dist;

pub fn serve(path: &str, headers: &HeaderMap) -> Response {
    let name = path.trim_start_matches('/');
    let (file, name) = match Dist::get(name) {
        Some(f) if !name.is_empty() => (f, name),
        // Missing files with an extension are errors; everything else is a dashboard page.
        _ if name.rsplit('/').next().is_some_and(|n| n.contains('.')) => return StatusCode::NOT_FOUND.into_response(),
        _ => match Dist::get("index.html") {
            Some(f) => (f, "index.html"),
            None => return (StatusCode::NOT_FOUND, "The dashboard was not built into this binary. Run ./build.sh").into_response(),
        },
    };
    let etag = format!("\"{}\"", &hex::encode(file.metadata.sha256_hash())[..32]);
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.to_str().is_ok_and(|v| v.contains(&etag))) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    // Hashed names never change; everything else is checked on each visit.
    let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    (
        [(header::CONTENT_TYPE, file.metadata.mimetype().to_string()), (header::CACHE_CONTROL, cache.into()), (header::ETAG, etag)],
        Body::from(file.data.into_owned()),
    )
        .into_response()
}
