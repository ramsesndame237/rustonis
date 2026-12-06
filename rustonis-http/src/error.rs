use std::collections::HashMap;

use http::StatusCode;
use serde_json::json;

use crate::response::{IntoResponse, Response};

/// Application error, converted into a JSON HTTP response.
///
/// Every error carries a stable, machine-readable `code` (AdonisJS / NestJS style),
/// so clients can branch on it without parsing the message.
///
/// ```json
/// { "error": "Not Found", "code": "E_NOT_FOUND", "message": "User 42 not found" }
/// ```
///
/// For `5xx` errors built from an internal error (`?` on an `anyhow::Error`), the
/// detail is logged but never sent to the client.
///
/// ```rust,ignore
/// pub async fn show(ctx: HttpContext) -> Result<JsonResponse<User>, AppError> {
///     let id: i64 = ctx.param("id")?;
///     let user = find(id).await?.ok_or_else(|| AppError::not_found("User not found"))?;
///     Ok(JsonResponse::ok(user))
/// }
/// ```
#[derive(Debug, Clone)]
pub struct AppError {
    status: StatusCode,
    code: &'static str,
    message: String,
    errors: Option<HashMap<String, Vec<String>>>,
    internal: Option<String>,
}

impl AppError {
    /// Builds an error with any status, code and message.
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            errors: None,
            internal: None,
        }
    }

    /// `400 Bad Request`
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "E_BAD_REQUEST", msg)
    }

    /// `401 Unauthorized`
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "E_UNAUTHORIZED_ACCESS", msg)
    }

    /// `403 Forbidden`
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "E_FORBIDDEN", msg)
    }

    /// `404 Not Found`
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "E_NOT_FOUND", msg)
    }

    /// `404` returned by the router when no route matches the path.
    pub fn route_not_found(method: &http::Method, path: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "E_ROUTE_NOT_FOUND",
            format!("Cannot {method} {path}"),
        )
    }

    /// `405` returned by the router when the path exists for other methods.
    pub fn method_not_allowed(method: &http::Method, path: &str) -> Self {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "E_METHOD_NOT_ALLOWED",
            format!("Method {method} is not allowed on {path}"),
        )
    }

    /// `413 Payload Too Large`
    pub fn payload_too_large() -> Self {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "E_PAYLOAD_TOO_LARGE",
            "Request body is too large",
        )
    }

    /// `422 Unprocessable Entity` with per-field validation messages.
    pub fn validation(message: impl Into<String>, errors: HashMap<String, Vec<String>>) -> Self {
        Self {
            errors: Some(errors),
            ..Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "E_VALIDATION_FAILURE",
                message,
            )
        }
    }

    /// `429 Too Many Requests`
    pub fn too_many_requests(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, "E_TOO_MANY_REQUESTS", msg)
    }

    /// `500 Internal Server Error`. The message is sent to the client as is:
    /// use [`AppError::from`] on an internal error to keep its detail private.
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "E_INTERNAL_SERVER_ERROR",
            msg,
        )
    }

    /// Replaces the machine-readable code.
    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = code;
        self
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn errors(&self) -> Option<&HashMap<String, Vec<String>>> {
        self.errors.as_ref()
    }

    /// Internal detail kept out of the response (logged for `5xx`).
    pub fn internal_detail(&self) -> Option<&str> {
        self.internal.as_deref()
    }

    fn from_internal(detail: String) -> Self {
        Self {
            internal: Some(detail),
            ..Self::internal("Internal Server Error")
        }
    }
}

impl AppError {
    /// Default JSON rendering. With `debug`, the internal detail of a `5xx` is
    /// included under `"detail"` (never enable it in production).
    pub fn to_json_response(&self, debug: bool) -> Response {
        let mut body = json!({
            "error": self.status.canonical_reason().unwrap_or("Error"),
            "code": self.code,
            "message": self.message,
        });
        if let Some(errors) = &self.errors {
            body["errors"] = json!(errors);
        }
        if debug {
            if let Some(detail) = &self.internal {
                body["detail"] = json!(detail);
            }
        }
        crate::response::json_response(self.status, &body)
    }
}

/// Renders the default JSON body and attaches the error to the response, so that
/// the server's [`ExceptionHandler`](crate::ExceptionHandler) can report it and
/// render it its own way.
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let mut response = self.to_json_response(false);
        response.extensions_mut().insert(self);
        response
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for AppError {}

/// `?` on any internal error yields a `500` whose detail stays server-side.
impl From<anyhow::Error> for AppError {
    fn from(err: anyhow::Error) -> Self {
        Self::from_internal(format!("{err:#}"))
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for AppError {
    fn from(err: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Self::from_internal(err.to_string())
    }
}

impl From<rustonis_core::ContainerError> for AppError {
    fn from(err: rustonis_core::ContainerError) -> Self {
        Self::from_internal(err.to_string())
    }
}
