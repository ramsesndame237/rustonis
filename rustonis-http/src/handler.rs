use std::{future::Future, pin::Pin, sync::Arc};

use crate::{
    context::HttpContext,
    response::{IntoResponse, Response},
};

/// Boxed, sendable future.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A route handler: any `async fn(HttpContext) -> impl IntoResponse`.
///
/// ```rust,ignore
/// async fn show(ctx: HttpContext) -> Result<JsonResponse<User>, AppError> { ... }
/// router.get("/users/{id}", show);
/// ```
pub trait Handler: Send + Sync + 'static {
    fn call(&self, ctx: HttpContext) -> BoxFuture<Response>;
}

impl<F, Fut, R> Handler for F
where
    F: Fn(HttpContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    fn call(&self, ctx: HttpContext) -> BoxFuture<Response> {
        let fut = (self)(ctx);
        Box::pin(async move { fut.await.into_response() })
    }
}

pub(crate) type SharedHandler = Arc<dyn Handler>;
