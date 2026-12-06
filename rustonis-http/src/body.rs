//! Request and response bodies.

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt, Empty, Full, Limited};
use hyper::body::Incoming;

use crate::error::AppError;

/// Response body. Boxed so that streaming bodies (SSE, files) can be added later
/// without changing the public `Response` type.
pub type Body = BoxBody<Bytes, Infallible>;

/// Builds a body from bytes, a `String`, a `&'static str`…
pub fn full(data: impl Into<Bytes>) -> Body {
    Full::new(data.into()).boxed()
}

/// Builds an empty body.
pub fn empty() -> Body {
    Empty::<Bytes>::new().boxed()
}

/// Body of an incoming request, before it is read.
pub enum RequestBody {
    /// Streamed from the socket by hyper.
    Incoming(Incoming),
    /// Already in memory (tests, or a body re-inserted by a middleware).
    Bytes(Bytes),
    /// Consumed by a previous read.
    Taken,
}

impl RequestBody {
    /// Reads the whole body, failing with `413` beyond `limit` bytes.
    pub(crate) async fn read(self, limit: usize) -> Result<Bytes, AppError> {
        match self {
            RequestBody::Bytes(bytes) if bytes.len() > limit => Err(AppError::payload_too_large()),
            RequestBody::Bytes(bytes) => Ok(bytes),
            RequestBody::Taken => Ok(Bytes::new()),
            RequestBody::Incoming(incoming) => {
                match Limited::new(incoming, limit).collect().await {
                    Ok(collected) => Ok(collected.to_bytes()),
                    Err(err) if err.is::<http_body_util::LengthLimitError>() => {
                        Err(AppError::payload_too_large())
                    }
                    Err(err) => Err(AppError::bad_request(format!(
                        "Failed to read request body: {err}"
                    ))),
                }
            }
        }
    }
}
