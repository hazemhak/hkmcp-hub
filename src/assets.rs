//! The dashboard, compiled into the executable.
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use std::{io::Write, sync::LazyLock};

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
    let mime = file.metadata.mimetype().to_string();
    let mut res = Response::new(Body::empty());
    let h = res.headers_mut();
    for (k, v) in [(header::CONTENT_TYPE, mime.as_str()), (header::CACHE_CONTROL, cache), (header::ETAG, &etag), (header::VARY, "accept-encoding")] {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(k, v);
        }
    }
    let squeezable = ["text/", "javascript", "json", "svg"].iter().any(|t| mime.contains(t)) && file.data.len() > 1024;
    let gzip = squeezable && headers.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("gzip"));
    if gzip {
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        *res.body_mut() = Body::from(compressed(name, &file.data));
    } else {
        *res.body_mut() = Body::from(file.data.into_owned());
    }
    res
}

/// Each file is compressed once and kept: there are only a handful of them.
fn compressed(name: &str, data: &[u8]) -> Bytes {
    static CACHE: LazyLock<dashmap::DashMap<String, Bytes>> = LazyLock::new(Default::default);
    if let Some(b) = CACHE.get(name) {
        return b.clone();
    }
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let b = Bytes::from(e.write_all(data).and_then(|()| e.finish()).unwrap_or_default());
    CACHE.insert(name.into(), b.clone());
    b
}
