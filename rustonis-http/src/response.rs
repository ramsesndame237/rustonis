use bytes::Bytes;
use http::{header, HeaderValue, StatusCode};
use serde::Serialize;

use crate::body::{self, Body};

/// HTTP response produced by Rustonis.
pub type Response = http::Response<Body>;

/// Anything a handler or middleware can return.
///
/// Implemented for strings, status codes, `JsonResponse`, `NoContent`, `AppError`,
/// `Result<T, E>` and tuples `(StatusCode, T)`. Other crates implement it for their
/// own types (`HtmlResponse` in `rustonis-views`).
pub trait IntoResponse {
    fn into_response(self) -> Response;
}

impl IntoResponse for Response {
    fn into_response(self) -> Response {
        self
    }
}

impl IntoResponse for StatusCode {
    fn into_response(self) -> Response {
        let mut res = Response::new(body::empty());
        *res.status_mut() = self;
        res
    }
}

impl IntoResponse for () {
    fn into_response(self) -> Response {
        StatusCode::OK.into_response()
    }
}

impl IntoResponse for &'static str {
    fn into_response(self) -> Response {
        text_response(StatusCode::OK, Bytes::from_static(self.as_bytes()))
    }
}

impl IntoResponse for String {
    fn into_response(self) -> Response {
        text_response(StatusCode::OK, Bytes::from(self))
    }
}

impl<T: IntoResponse> IntoResponse for (StatusCode, T) {
    fn into_response(self) -> Response {
        let mut res = self.1.into_response();
        *res.status_mut() = self.0;
        res
    }
}

impl<T: IntoResponse, E: IntoResponse> IntoResponse for Result<T, E> {
    fn into_response(self) -> Response {
        match self {
            Ok(value) => value.into_response(),
            Err(err) => err.into_response(),
        }
    }
}

/// Typed JSON response.
///
/// ```rust,ignore
/// pub async fn index(_ctx: HttpContext) -> JsonResponse<Vec<User>> {
///     JsonResponse::ok(users)
/// }
/// ```
pub struct JsonResponse<T: Serialize> {
    status: StatusCode,
    data: T,
}

impl<T: Serialize> JsonResponse<T> {
    /// `200 OK`
    pub fn ok(data: T) -> Self {
        Self::with_status(StatusCode::OK, data)
    }

    /// `201 Created`
    pub fn created(data: T) -> Self {
        Self::with_status(StatusCode::CREATED, data)
    }

    /// Any status.
    pub fn with_status(status: StatusCode, data: T) -> Self {
        Self { status, data }
    }
}

impl<T: Serialize> IntoResponse for JsonResponse<T> {
    fn into_response(self) -> Response {
        json_response(self.status, &self.data)
    }
}

/// `204 No Content`, for deletions and other actions without a body.
pub struct NoContent;

impl IntoResponse for NoContent {
    fn into_response(self) -> Response {
        StatusCode::NO_CONTENT.into_response()
    }
}

/// Serializes `data` as a JSON response. A serialization failure becomes a `500`.
pub(crate) fn json_response<T: Serialize + ?Sized>(status: StatusCode, data: &T) -> Response {
    match serde_json::to_vec(data) {
        Ok(bytes) => {
            let mut res = Response::new(body::full(bytes));
            *res.status_mut() = status;
            res.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            res
        }
        Err(err) => {
            tracing::error!(error = %err, "failed to serialize JSON response");
            let mut res = Response::new(body::full(
                r#"{"error":"Internal Server Error","code":"E_INTERNAL_SERVER_ERROR","message":"Internal Server Error"}"#,
            ));
            *res.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            res.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            res
        }
    }
}

fn text_response(status: StatusCode, bytes: Bytes) -> Response {
    let mut res = Response::new(body::full(bytes));
    *res.status_mut() = status;
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    res
}
