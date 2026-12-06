//! Small built-in middleware: request logging, timeout, per-route body limit.

use std::time::{Duration, Instant};

use http::StatusCode;

use crate::{
    context::HttpContext,
    error::AppError,
    handler::BoxFuture,
    middleware::{Middleware, Next},
    response::{IntoResponse, Response},
};

/// Logs one line per request: method, path, status, duration, client IP.
/// `5xx` at `error`, `4xx` at `warn`, the rest at `info`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RequestLogger;

impl Middleware for RequestLogger {
    fn handle(&self, ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        let started = Instant::now();
        let method = ctx.request().method().clone();
        let path = ctx.request().path().to_owned();
        let ip = ctx.request().ip();

        Box::pin(async move {
            let res = next.run(ctx).await;
            let status = res.status().as_u16();
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            if res.status().is_server_error() {
                tracing::error!(%method, %path, status, elapsed_ms, %ip, "request");
            } else if res.status().is_client_error() {
                tracing::warn!(%method, %path, status, elapsed_ms, %ip, "request");
            } else {
                tracing::info!(%method, %path, status, elapsed_ms, %ip, "request");
            }
            res
        })
    }
}

/// Aborts the rest of the chain after `duration` and answers
/// `503 Service Unavailable` (`E_REQUEST_TIMEOUT`).
///
/// The handler's future is dropped: work it started in other tasks keeps running.
#[derive(Debug, Clone, Copy)]
pub struct Timeout(pub Duration);

impl Middleware for Timeout {
    fn handle(&self, ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        let duration = self.0;
        Box::pin(async move {
            match tokio::time::timeout(duration, next.run(ctx)).await {
                Ok(res) => res,
                Err(_) => AppError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "E_REQUEST_TIMEOUT",
                    "The request took too long to process",
                )
                .into_response(),
            }
        })
    }
}

/// Overrides the server's request body limit for the routes it wraps, e.g. a
/// larger one for uploads.
#[derive(Debug, Clone, Copy)]
pub struct BodyLimit(pub usize);

impl Middleware for BodyLimit {
    fn handle(&self, mut ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        ctx.set_body_limit(self.0);
        Box::pin(next.run(ctx))
    }
}
