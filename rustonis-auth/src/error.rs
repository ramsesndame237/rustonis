use rustonis_http::{AppError, IntoResponse, Response};
use thiserror::Error;

/// Errors produced by `rustonis-auth`.
#[derive(Debug, Error)]
pub enum AuthError {
    #[error("Missing authorization token")]
    MissingToken,

    #[error("Malformed authorization token")]
    MalformedToken,

    #[error("Invalid token: {0}")]
    InvalidToken(#[from] jsonwebtoken::errors::Error),

    #[error("Auth configuration error: {0}")]
    Config(String),

    #[error("Password error: {0}")]
    Password(String),

    #[error("Forbidden: insufficient permissions")]
    Forbidden,
}

/// `401` for token problems (without the JWT library's detail), `403` for
/// permissions, `500` with a private detail for configuration and hashing errors.
impl From<AuthError> for AppError {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::MissingToken | AuthError::MalformedToken => {
                AppError::unauthorized(err.to_string())
            }
            AuthError::InvalidToken(_) => AppError::unauthorized("Invalid or expired token"),
            AuthError::Forbidden => AppError::forbidden(err.to_string()),
            AuthError::Config(_) | AuthError::Password(_) => {
                AppError::from(Box::<dyn std::error::Error + Send + Sync>::from(
                    err.to_string(),
                ))
            }
        }
    }
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        AppError::from(self).into_response()
    }
}
