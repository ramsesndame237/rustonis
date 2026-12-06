//! HTTP integration: the `JwtAuth` middleware, `ctx.auth()` and role guards.
//!
//! ```rust,ignore
//! use rustonis_auth::prelude::*;
//!
//! let jwt = JwtAuth::new(JwtConfig::from_env()?); // configuration read once, at boot
//!
//! router.group("/api", |r| {
//!     r.get("/me", me);
//!     r.delete("/users/{id}", destroy).guard(require_role("admin"));
//! })
//! .middleware(jwt.clone());                        // 401 without a valid token
//!
//! router.get("/feed", feed).middleware(jwt.optional()); // anonymous allowed
//!
//! async fn me(ctx: HttpContext) -> Result<String, AppError> {
//!     let user = ctx.auth().user()?;                // 401 if not authenticated
//!     Ok(format!("Hello, {}", user.sub))
//! }
//! ```

use std::sync::Arc;

use rustonis_http::{
    header, AppError, BoxFuture, HttpContext, IntoResponse, Middleware, Next, Response,
};

use crate::{AuthError, Claims, JwtConfig};

/// Claims of the authenticated user, stored in the request extensions by [`JwtAuth`].
#[derive(Debug, Clone)]
struct Authenticated(Claims);

/// Verifies the `Authorization: Bearer <jwt>` header.
///
/// - **Required** (default): answers `401` when the token is missing, malformed,
///   badly signed or expired.
/// - **Optional** ([`JwtAuth::optional`]): a valid token authenticates the user,
///   anything else continues anonymously.
#[derive(Clone)]
pub struct JwtAuth {
    config: Arc<JwtConfig>,
    optional: bool,
}

impl JwtAuth {
    pub fn new(config: JwtConfig) -> Self {
        Self {
            config: Arc::new(config),
            optional: false,
        }
    }

    /// Reads the configuration from `JWT_SECRET`, `JWT_EXPIRES_IN`, `JWT_ALGORITHM`.
    pub fn from_env() -> Result<Self, AuthError> {
        Ok(Self::new(JwtConfig::from_env()?))
    }

    /// Same configuration, without rejecting anonymous requests.
    pub fn optional(&self) -> Self {
        Self {
            config: Arc::clone(&self.config),
            optional: true,
        }
    }

    fn authenticate(&self, ctx: &HttpContext) -> Result<Claims, AuthError> {
        let value = ctx
            .request()
            .header(header::AUTHORIZATION.as_str())
            .ok_or(AuthError::MissingToken)?;
        let token = bearer_token(value).ok_or(AuthError::MalformedToken)?;
        self.config.verify(token)
    }
}

/// Token of a `Bearer` credential. The scheme is case-insensitive (RFC 7235).
fn bearer_token(value: &str) -> Option<&str> {
    let (scheme, token) = value.trim().split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

impl Middleware for JwtAuth {
    fn handle(&self, mut ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        match self.authenticate(&ctx) {
            Ok(claims) => {
                ctx.extensions_mut().insert(Authenticated(claims));
                Box::pin(next.run(ctx))
            }
            Err(_) if self.optional => Box::pin(next.run(ctx)),
            Err(err) => {
                let res = err.into_response();
                Box::pin(async move { res })
            }
        }
    }
}

/// Authentication state of the current request, from `ctx.auth()`.
pub struct Auth<'a> {
    claims: Option<&'a Claims>,
}

impl<'a> Auth<'a> {
    /// The authenticated user, or `401`.
    pub fn user(&self) -> Result<&'a Claims, AppError> {
        self.claims
            .ok_or_else(|| AppError::unauthorized("Authentication required"))
    }

    /// Whether the request is authenticated.
    pub fn check(&self) -> bool {
        self.claims.is_some()
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.claims.is_some_and(|c| c.has_role(role))
    }

    /// `401` if anonymous, `403` without the role.
    pub fn require_role(&self, role: &str) -> Result<(), AppError> {
        if self.user()?.has_role(role) {
            Ok(())
        } else {
            Err(AuthError::Forbidden.into())
        }
    }
}

/// Adds `ctx.auth()` to [`HttpContext`].
pub trait AuthExt {
    fn auth(&self) -> Auth<'_>;
}

impl AuthExt for HttpContext {
    fn auth(&self) -> Auth<'_> {
        Auth {
            claims: self.extensions().get::<Authenticated>().map(|a| &a.0),
        }
    }
}

/// Guard requiring an authenticated user with `role` (`401` / `403`).
/// Place it after a [`JwtAuth`] middleware.
pub fn require_role(role: &'static str) -> impl Fn(&HttpContext) -> Result<(), AppError> {
    move |ctx: &HttpContext| ctx.auth().require_role(role)
}

/// Route metadata listing the roles allowed on a route or group, enforced by
/// [`roles_guard`]. A route's value replaces its group's.
///
/// ```rust,ignore
/// router.group("/admin", |r| {
///     r.get("/stats", stats);
///     r.delete("/users/{id}", destroy).meta(Roles(&["superadmin"]));
/// })
/// .middleware(jwt)
/// .meta(Roles(&["admin", "superadmin"]))
/// .guard(roles_guard);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Roles(pub &'static [&'static str]);

/// Guard enforcing [`Roles`] metadata. Routes without it are left open
/// (authentication itself is [`JwtAuth`]'s job).
pub fn roles_guard(ctx: &HttpContext) -> Result<(), AppError> {
    let Some(Roles(allowed)) = ctx.route().and_then(|r| r.meta::<Roles>()).copied() else {
        return Ok(());
    };
    let user = ctx.auth().user()?;
    if allowed.iter().any(|role| user.has_role(role)) {
        Ok(())
    } else {
        Err(AuthError::Forbidden.into())
    }
}

#[cfg(test)]
mod tests {
    use super::bearer_token;

    #[test]
    fn bearer_scheme_is_case_insensitive_and_trimmed() {
        assert_eq!(bearer_token("Bearer abc"), Some("abc"));
        assert_eq!(bearer_token("bearer   abc "), Some("abc"));
        assert_eq!(bearer_token("BEARER abc"), Some("abc"));
    }

    #[test]
    fn other_schemes_and_empty_tokens_are_rejected() {
        assert_eq!(bearer_token("Basic dXNlcjpwYXNz"), None);
        assert_eq!(bearer_token("Bearer"), None);
        assert_eq!(bearer_token("Bearer   "), None);
        assert_eq!(bearer_token("abc"), None);
    }
}
