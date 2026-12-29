use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

/// An error the API can show. Internal causes are logged, never returned.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    /// More about the error, for programs. Shown next to the code.
    pub data: Option<serde_json::Value>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), data: None }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }
    pub fn not_found(what: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", format!("{what} not found"))
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", message)
    }
    pub fn upstream(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "upstream_error", message)
    }
    pub fn internal(cause: impl std::fmt::Display) -> Self {
        tracing::error!(target: "hub::api", "internal error: {cause}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Internal error. See the live logs for details.")
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut e = json!({"code": self.code, "message": self.message});
        if let (Some(serde_json::Value::Object(d)), Some(e)) = (self.data, e.as_object_mut()) {
            e.extend(d);
        }
        (self.status, Json(json!({"error": e}))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        match &e {
            sqlx::Error::RowNotFound => Self::not_found("Item"),
            sqlx::Error::Database(d) if d.is_unique_violation() => Self::conflict("That name is already in use"),
            sqlx::Error::Database(d) if d.is_foreign_key_violation() => Self::bad("This refers to something that no longer exists"),
            _ => Self::internal(e),
        }
    }
}
impl From<anyhow_lite::Error> for ApiError {
    fn from(e: anyhow_lite::Error) -> Self {
        Self::internal(e)
    }
}
impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        Self::internal(e)
    }
}
impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        Self::internal(e)
    }
}

/// A boxed error with string context, enough for this crate's startup and background code.
pub mod anyhow_lite {
    pub struct Error(String);
    pub type Result<T, E = Error> = std::result::Result<T, E>;

    impl Error {
        pub fn msg(m: impl Into<String>) -> Self {
            Self(m.into())
        }
    }
    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::fmt::Debug for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl<E: std::error::Error> From<E> for Error {
        fn from(e: E) -> Self {
            let mut text = e.to_string();
            let mut source = e.source();
            while let Some(s) = source {
                let part = s.to_string();
                if !text.contains(&part) {
                    text.push_str(": ");
                    text.push_str(&part);
                }
                source = s.source();
            }
            Self(text)
        }
    }

    pub trait Context<T> {
        fn context(self, m: impl std::fmt::Display) -> Result<T>;
    }
    impl<T, E: Into<Error>> Context<T> for std::result::Result<T, E> {
        fn context(self, m: impl std::fmt::Display) -> Result<T> {
            self.map_err(|e| Error(format!("{m}: {}", e.into())))
        }
    }
    impl<T> Context<T> for Option<T> {
        fn context(self, m: impl std::fmt::Display) -> Result<T> {
            self.ok_or_else(|| Error(m.to_string()))
        }
    }
}
#[macro_export]
macro_rules! bail {
    ($($t:tt)*) => { return Err($crate::error::anyhow_lite::Error::msg(format!($($t)*)).into()) };
}
