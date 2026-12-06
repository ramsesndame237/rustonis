//! Guards: authorization checks run after middleware, right before the handler
//! (NestJS's `CanActivate`).
//!
//! A guard only answers "may this request reach the handler?". It cannot change
//! the response: on refusal, its `AppError` goes to the exception handler.
//!
//! Any `Fn(&HttpContext) -> Result<(), AppError>` is a guard. Combined with
//! typed route metadata, this gives declarative authorization:
//!
//! ```rust,ignore
//! #[derive(Clone)]
//! struct Roles(&'static [&'static str]);
//!
//! fn roles_guard(ctx: &HttpContext) -> Result<(), AppError> {
//!     let Some(Roles(required)) = ctx.route().and_then(|r| r.meta::<Roles>()) else {
//!         return Ok(()); // route has no role requirement
//!     };
//!     let user_roles = ctx.extensions().get::<UserRoles>().ok_or_else(|| AppError::unauthorized("Login required"))?;
//!     if required.iter().any(|r| user_roles.has(r)) { Ok(()) } else { Err(AppError::forbidden("Insufficient role")) }
//! }
//!
//! router.group("/admin", |r| {
//!     r.get("/stats", stats);
//!     r.delete("/users/{id}", destroy).meta(Roles(&["superadmin"]));
//! })
//! .meta(Roles(&["admin"]))
//! .guard(roles_guard);
//! ```
//!
//! For a guard that needs to `await` (database lookup…), implement [`Guard`] on a struct.

use std::{future::Future, pin::Pin, sync::Arc};

use crate::{
    context::HttpContext,
    error::AppError,
    handler::{BoxFuture, Handler, SharedHandler},
    response::{IntoResponse, Response},
};

/// Future returned by [`Guard::check`]. It may borrow the guard and the context.
pub type GuardFuture<'a> = Pin<Box<dyn Future<Output = Result<(), AppError>> + Send + 'a>>;

/// Decides whether a request may reach its handler.
pub trait Guard: Send + Sync + 'static {
    fn check<'a>(&'a self, ctx: &'a HttpContext) -> GuardFuture<'a>;
}

impl<F> Guard for F
where
    F: Fn(&HttpContext) -> Result<(), AppError> + Send + Sync + 'static,
{
    fn check<'a>(&'a self, ctx: &'a HttpContext) -> GuardFuture<'a> {
        let result = (self)(ctx);
        Box::pin(async move { result })
    }
}

pub(crate) type SharedGuard = Arc<dyn Guard>;

/// Runs the guards in order, then the handler if all of them allow the request.
pub(crate) struct Guarded {
    pub(crate) guards: Arc<[SharedGuard]>,
    pub(crate) handler: SharedHandler,
}

impl Handler for Guarded {
    fn call(&self, ctx: HttpContext) -> BoxFuture<Response> {
        let guards = Arc::clone(&self.guards);
        let handler = Arc::clone(&self.handler);
        Box::pin(async move {
            for guard in guards.iter() {
                if let Err(err) = guard.check(&ctx).await {
                    return err.into_response();
                }
            }
            handler.call(ctx).await
        })
    }
}
