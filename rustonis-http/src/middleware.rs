use std::{future::Future, sync::Arc};

use crate::{
    context::HttpContext,
    handler::{BoxFuture, SharedHandler},
    response::Response,
};

/// A middleware wraps the rest of the chain: it can act before and after it,
/// or answer directly without calling `next`.
///
/// Any `async fn(HttpContext, Next) -> Response` is a middleware:
///
/// ```rust,ignore
/// async fn log_requests(ctx: HttpContext, next: Next) -> Response {
///     let started = std::time::Instant::now();
///     let path = ctx.request().path().to_owned();
///     let response = next.run(ctx).await;
///     tracing::info!(%path, status = %response.status(), elapsed = ?started.elapsed());
///     response
/// }
/// ```
pub trait Middleware: Send + Sync + 'static {
    fn handle(&self, ctx: HttpContext, next: Next) -> BoxFuture<Response>;
}

impl<F, Fut> Middleware for F
where
    F: Fn(HttpContext, Next) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    fn handle(&self, ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        Box::pin((self)(ctx, next))
    }
}

pub(crate) type SharedMiddleware = Arc<dyn Middleware>;

/// The rest of the middleware chain, ending with the handler.
pub struct Next {
    chain: Arc<[SharedMiddleware]>,
    index: usize,
    endpoint: SharedHandler,
}

impl Next {
    pub(crate) fn new(chain: Arc<[SharedMiddleware]>, endpoint: SharedHandler) -> Self {
        Self {
            chain,
            index: 0,
            endpoint,
        }
    }

    /// Runs the next middleware, or the handler at the end of the chain.
    pub async fn run(self, ctx: HttpContext) -> Response {
        match self.chain.get(self.index).cloned() {
            Some(middleware) => {
                let next = Next {
                    chain: self.chain,
                    index: self.index + 1,
                    endpoint: self.endpoint,
                };
                middleware.handle(ctx, next).await
            }
            None => self.endpoint.call(ctx).await,
        }
    }
}
