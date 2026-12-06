//! Rendering views from the [`HttpContext`].

use rustonis_http::{AppError, HttpContext};
use serde::Serialize;

use crate::{HtmlResponse, View, ViewError};

/// Adds `ctx.view(template, &data)` to [`HttpContext`], rendering with the
/// engine registered through [`View::init`].
///
/// ```rust,ignore
/// use rustonis_views::prelude::*;
///
/// pub async fn show(ctx: HttpContext) -> Result<HtmlResponse, AppError> {
///     let user = find_user(ctx.param("id")?).await?;
///     ctx.view("users/show.html", &user)
/// }
/// ```
pub trait ViewExt {
    /// `500` if the engine is not initialized or the template fails to render
    /// (the detail is logged, not sent to the client).
    fn view<C: Serialize>(&self, template: &str, data: &C) -> Result<HtmlResponse, AppError>;
}

impl ViewExt for HttpContext {
    fn view<C: Serialize>(&self, template: &str, data: &C) -> Result<HtmlResponse, AppError> {
        Ok(HtmlResponse::ok(View::render(template, data)?))
    }
}

/// Template errors are internal: `500` with the detail kept server-side.
impl From<ViewError> for AppError {
    fn from(err: ViewError) -> Self {
        AppError::from(Box::<dyn std::error::Error + Send + Sync>::from(format!(
            "view rendering failed: {err}"
        )))
    }
}
