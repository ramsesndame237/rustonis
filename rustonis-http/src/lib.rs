//! `rustonis-http` — the Rustonis HTTP layer, built on hyper + tokio (ADR-004).
//!
//! One context per request ([`HttpContext`]), a router with groups and
//! per-route middleware, and a server with graceful shutdown.
//!
//! ```rust,no_run
//! use rustonis_http::prelude::*;
//!
//! async fn show(ctx: HttpContext) -> Result<JsonResponse<serde_json::Value>, AppError> {
//!     let id: u64 = ctx.param("id")?;
//!     Ok(JsonResponse::ok(serde_json::json!({ "id": id })))
//! }
//!
//! # async fn run() -> Result<(), ServerError> {
//! let mut router = Router::new();
//! router.get("/", |_ctx: HttpContext| async { "Hello from Rustonis" });
//! router.group("/api", |r| {
//!     r.get("/users/{id}", show);
//! });
//!
//! HttpServer::new(router).serve(3333).await
//! # }
//! ```

mod app;
pub mod body;
mod builtin;
mod context;
pub mod cors;
mod error;
mod exception;
mod guard;
mod handler;
mod middleware;
pub mod ratelimit;
mod response;
mod router;
mod server;
pub mod testing;
mod tree;

pub use app::ServerConfig;
pub use body::Body;
pub use builtin::{BodyLimit, RequestLogger, Timeout};
pub use context::{HttpContext, Request, RouteInfo};
pub use cors::Cors;
pub use error::AppError;
pub use exception::{default_report, DefaultExceptionHandler, ErrorContext, ExceptionHandler};
pub use guard::{Guard, GuardFuture};
pub use handler::{BoxFuture, Handler};
pub use middleware::{Middleware, Next};
pub use ratelimit::RateLimit;
pub use response::{IntoResponse, JsonResponse, NoContent, Response};
pub use router::{GroupHandle, RouteHandle, Router};
pub use server::{HttpServer, ServerError};
pub use testing::{TestClient, TestRequest, TestResponse};

/// Re-exported so applications do not need a direct dependency on `http`.
pub use http::{header, HeaderMap, Method, StatusCode};

pub mod prelude {
    pub use crate::{
        AppError, BodyLimit, Cors, ErrorContext, ExceptionHandler, Guard, GuardFuture, HttpContext,
        HttpServer, IntoResponse, JsonResponse, Method, Middleware, Next, NoContent, RateLimit,
        RequestLogger, Response, Router, ServerError, StatusCode, Timeout,
    };
}
