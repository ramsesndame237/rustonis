//! Validation of request input from the [`HttpContext`] (NestJS's `ValidationPipe`,
//! as an explicit call).

use std::future::Future;

use rustonis_http::{AppError, HttpContext};
use serde::de::DeserializeOwned;

use crate::{Validate, ValidationErrors};

/// Adds `ctx.validate::<T>()` and `ctx.validate_query::<T>()` to [`HttpContext`].
///
/// ```rust,ignore
/// use rustonis_validator::prelude::*;
///
/// #[derive(Deserialize, Validate)]
/// struct CreateUser {
///     #[validate(email)]
///     email: String,
///     #[validate(min_length = 8)]
///     password: String,
/// }
///
/// pub async fn store(mut ctx: HttpContext) -> Result<JsonResponse<User>, AppError> {
///     let input = ctx.validate::<CreateUser>().await?; // 400 bad JSON, 422 invalid
///     // `input` is guaranteed valid here
/// }
/// ```
pub trait ValidateExt {
    /// Reads the JSON body into `T` and validates it.
    /// `400 E_BAD_REQUEST` if the body is not valid JSON for `T`,
    /// `422 E_VALIDATION_FAILURE` with per-field messages if a rule fails.
    fn validate<T>(&mut self) -> impl Future<Output = Result<T, AppError>> + Send
    where
        T: DeserializeOwned + Validate + Send;

    /// Same as [`validate`](ValidateExt::validate), for the query string.
    fn validate_query<T>(&self) -> Result<T, AppError>
    where
        T: DeserializeOwned + Validate;
}

impl ValidateExt for HttpContext {
    async fn validate<T>(&mut self) -> Result<T, AppError>
    where
        T: DeserializeOwned + Validate + Send,
    {
        let value: T = self.json().await?;
        value.validate()?;
        Ok(value)
    }

    fn validate_query<T>(&self) -> Result<T, AppError>
    where
        T: DeserializeOwned + Validate,
    {
        let value: T = self.query()?;
        value.validate()?;
        Ok(value)
    }
}

/// Validation errors become `422 Unprocessable Entity` with per-field messages.
impl From<ValidationErrors> for AppError {
    fn from(errors: ValidationErrors) -> Self {
        AppError::validation("Validation failed", errors.into_fields())
    }
}
