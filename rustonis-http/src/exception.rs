//! Global exception handler (AdonisJS's `app/exceptions/handler`, NestJS's
//! exception filters).
//!
//! Every `AppError` turned into a response — by the router (404, 405), a
//! middleware, a guard, a handler or a panic — goes through it once, at the end
//! of the pipeline: `report` logs it, `render` builds the response sent.
//!
//! ```rust,ignore
//! struct HtmlErrors;
//!
//! impl ExceptionHandler for HtmlErrors {
//!     fn render(&self, error: &AppError, ctx: &ErrorContext) -> Response {
//!         if ctx.path().starts_with("/api") {
//!             return error.to_json_response(false);
//!         }
//!         (error.status(), format!("<h1>{}</h1>", error.message())).into_response()
//!     }
//! }
//!
//! HttpServer::new(router).exception_handler(HtmlErrors)
//! ```

use std::net::IpAddr;

use http::Method;

use crate::{error::AppError, response::Response};

/// What is known about the failed request once the pipeline has run.
#[derive(Debug, Clone)]
pub struct ErrorContext {
    pub(crate) method: Method,
    pub(crate) path: String,
    pub(crate) ip: IpAddr,
}

impl ErrorContext {
    pub fn method(&self) -> &Method {
        &self.method
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn ip(&self) -> IpAddr {
        self.ip
    }
}

/// Reports and renders errors. Both methods have defaults: override only what you need.
pub trait ExceptionHandler: Send + Sync + 'static {
    /// Logs the error. Default: `5xx` at `error` level with the internal detail,
    /// `4xx` at `debug` level.
    fn report(&self, error: &AppError, ctx: &ErrorContext) {
        default_report(error, ctx);
    }

    /// Builds the response. Default: the JSON body `{ error, code, message, errors? }`.
    /// Headers set on the original response (e.g. `Allow`, `Retry-After`, CORS)
    /// are kept unless the rendered response sets them itself.
    fn render(&self, error: &AppError, _ctx: &ErrorContext) -> Response {
        error.to_json_response(false)
    }
}

/// The handler used when none is configured.
///
/// With [`debug`](DefaultExceptionHandler::debug), `5xx` responses include the
/// internal error detail: useful in development, a leak in production.
#[derive(Debug, Clone, Default)]
pub struct DefaultExceptionHandler {
    debug: bool,
}

impl DefaultExceptionHandler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn debug(mut self, enabled: bool) -> Self {
        self.debug = enabled;
        self
    }
}

impl ExceptionHandler for DefaultExceptionHandler {
    fn render(&self, error: &AppError, _ctx: &ErrorContext) -> Response {
        error.to_json_response(self.debug)
    }
}

/// Logging used by the default [`ExceptionHandler::report`].
pub fn default_report(error: &AppError, ctx: &ErrorContext) {
    if error.status().is_server_error() {
        tracing::error!(
            method = %ctx.method,
            path = %ctx.path,
            status = error.status().as_u16(),
            code = error.code(),
            message = error.message(),
            detail = error.internal_detail().unwrap_or(""),
            "request failed"
        );
    } else {
        tracing::debug!(
            method = %ctx.method,
            path = %ctx.path,
            status = error.status().as_u16(),
            code = error.code(),
            "request rejected"
        );
    }
}
