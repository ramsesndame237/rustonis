//! `rustonis-auth` — Authentication & password hashing for Rustonis.
//!
//! ## Quick Start
//!
//! ```rust,no_run
//! use rustonis_auth::{JwtConfig, Claims, BcryptHasher, PasswordHasher};
//!
//! // ── JWT ──────────────────────────────────────────────────────────────────
//! // JWT_SECRET must be set in the environment.
//! // (at least 32 bytes, e.g. `openssl rand -base64 48`)
//! let cfg   = JwtConfig::from_env().unwrap();
//! let token = cfg.issue("user-42", Some("admin")).unwrap();
//! let claims = cfg.verify(&token).unwrap();
//! assert_eq!(claims.sub, "user-42");
//!
//! // ── Passwords ────────────────────────────────────────────────────────────
//! let hasher = BcryptHasher::default();
//! let hash   = hasher.hash("my-password").unwrap();
//! assert!(hasher.verify("my-password", &hash).unwrap());
//! ```
//!
//! ## Route Protection
//!
//! [`JwtAuth`] verifies the bearer token, [`AuthExt::auth`] reads the user,
//! [`require_role`] and [`roles_guard`] authorize:
//!
//! ```rust,no_run
//! use rustonis_auth::prelude::*;
//! use rustonis_http::prelude::*;
//!
//! # fn routes() -> Result<Router, AuthError> {
//! let jwt = JwtAuth::from_env()?;
//! let mut router = Router::new();
//! router
//!     .group("/api", |r| {
//!         r.get("/me", |ctx: HttpContext| async move {
//!             let user = ctx.auth().user()?;
//!             Ok::<_, AppError>(format!("Hello, {}", user.sub))
//!         });
//!         r.delete("/users/{id}", |_ctx: HttpContext| async { NoContent })
//!             .guard(require_role("admin"));
//!     })
//!     .middleware(jwt);
//! # Ok(router)
//! # }
//! ```

mod claims;
mod config;
mod error;
mod middleware;
mod password;

pub use claims::Claims;
pub use config::JwtConfig;
pub use error::AuthError;
pub use middleware::{require_role, roles_guard, Auth, AuthExt, JwtAuth, Roles};
pub use password::{BcryptHasher, PasswordHasher};

pub mod prelude {
    pub use super::{
        require_role, roles_guard, AuthError, AuthExt, BcryptHasher, Claims, JwtAuth, JwtConfig,
        PasswordHasher, Roles,
    };
}
