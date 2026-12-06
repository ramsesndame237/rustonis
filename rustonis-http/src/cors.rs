//! CORS middleware. Register it as a **global** middleware so that preflight
//! `OPTIONS` requests are answered before routing.
//!
//! ```rust,ignore
//! HttpServer::new(router).middleware(
//!     Cors::new()
//!         .allow_origin("https://app.example.com")
//!         .allow_credentials(true)
//!         .max_age(Duration::from_secs(600)),
//! )
//! ```

use std::time::Duration;

use http::{header, HeaderName, HeaderValue, Method, StatusCode};

use crate::{
    context::HttpContext,
    handler::BoxFuture,
    middleware::{Middleware, Next},
    response::{IntoResponse, Response},
};

#[derive(Debug, Clone)]
enum Origins {
    Any,
    List(Vec<HeaderValue>),
}

#[derive(Debug, Clone)]
enum Headers {
    /// Echo the headers the browser asks for.
    Mirror,
    List(Vec<HeaderName>),
}

/// Cross-Origin Resource Sharing policy.
///
/// [`Cors::new`] allows no origin: add them explicitly. Allowing any origin
/// together with credentials is refused (it would let any website make
/// authenticated requests on behalf of your users).
#[derive(Debug, Clone)]
pub struct Cors {
    origins: Origins,
    methods: Vec<Method>,
    headers: Headers,
    expose: Vec<HeaderName>,
    credentials: bool,
    max_age: Option<Duration>,
}

impl Default for Cors {
    fn default() -> Self {
        Self::new()
    }
}

impl Cors {
    /// No origin allowed; common methods; `Content-Type` and `Authorization` headers.
    pub fn new() -> Self {
        Self {
            origins: Origins::List(Vec::new()),
            methods: vec![
                Method::GET,
                Method::HEAD,
                Method::POST,
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
            ],
            headers: Headers::List(vec![header::CONTENT_TYPE, header::AUTHORIZATION]),
            expose: Vec::new(),
            credentials: false,
            max_age: None,
        }
    }

    /// Any origin and any requested header, without credentials. For public APIs
    /// and development.
    pub fn permissive() -> Self {
        Self::new().allow_any_origin().allow_any_header()
    }

    /// Allows an origin such as `https://app.example.com`.
    ///
    /// # Panics
    /// If the origin is not a valid header value.
    pub fn allow_origin(mut self, origin: &str) -> Self {
        let value = HeaderValue::from_str(origin).expect("invalid CORS origin");
        match &mut self.origins {
            Origins::List(list) => list.push(value),
            Origins::Any => {}
        }
        self
    }

    /// Allows every origin.
    ///
    /// # Panics
    /// If credentials are allowed.
    pub fn allow_any_origin(mut self) -> Self {
        assert!(
            !self.credentials,
            "CORS: allow_any_origin() cannot be combined with allow_credentials(true); list the origins instead"
        );
        self.origins = Origins::Any;
        self
    }

    pub fn allow_methods(mut self, methods: impl IntoIterator<Item = Method>) -> Self {
        self.methods = methods.into_iter().collect();
        self
    }

    /// # Panics
    /// On an invalid header name.
    pub fn allow_headers<'a>(mut self, headers: impl IntoIterator<Item = &'a str>) -> Self {
        self.headers = Headers::List(
            headers
                .into_iter()
                .map(|h| HeaderName::try_from(h).expect("invalid header name"))
                .collect(),
        );
        self
    }

    /// Accepts whatever headers the browser asks for in the preflight.
    pub fn allow_any_header(mut self) -> Self {
        self.headers = Headers::Mirror;
        self
    }

    /// Response headers readable by the browser script.
    ///
    /// # Panics
    /// On an invalid header name.
    pub fn expose_headers<'a>(mut self, headers: impl IntoIterator<Item = &'a str>) -> Self {
        self.expose = headers
            .into_iter()
            .map(|h| HeaderName::try_from(h).expect("invalid header name"))
            .collect();
        self
    }

    /// Allows cookies and `Authorization` to be sent cross-origin.
    ///
    /// # Panics
    /// If any origin is allowed.
    pub fn allow_credentials(mut self, enabled: bool) -> Self {
        assert!(
            !(enabled && matches!(self.origins, Origins::Any)),
            "CORS: allow_credentials(true) cannot be combined with allow_any_origin(); list the origins instead"
        );
        self.credentials = enabled;
        self
    }

    /// How long browsers may cache a preflight answer.
    pub fn max_age(mut self, max_age: Duration) -> Self {
        self.max_age = Some(max_age);
        self
    }

    /// `Access-Control-Allow-Origin` value for this request origin, if allowed.
    fn allow_origin_value(&self, origin: &HeaderValue) -> Option<HeaderValue> {
        match &self.origins {
            Origins::Any if !self.credentials => Some(HeaderValue::from_static("*")),
            Origins::Any => Some(origin.clone()),
            Origins::List(list) => list.contains(origin).then(|| origin.clone()),
        }
    }

    fn apply_common(&self, res: &mut Response, allow_origin: HeaderValue) {
        let headers = res.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, allow_origin);
        if self.credentials {
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
        }
    }

    fn preflight(&self, ctx: &HttpContext, origin: &HeaderValue) -> Response {
        let mut res = StatusCode::NO_CONTENT.into_response();
        res.headers_mut().append(
            header::VARY,
            HeaderValue::from_static(
                "Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
            ),
        );

        let Some(allow_origin) = self.allow_origin_value(origin) else {
            // No CORS headers: the browser blocks the actual request.
            return res;
        };
        self.apply_common(&mut res, allow_origin);

        let methods = self
            .methods
            .iter()
            .map(Method::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let allow_headers = match &self.headers {
            Headers::Mirror => ctx
                .request()
                .headers()
                .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
                .cloned(),
            Headers::List(list) => {
                let joined = list
                    .iter()
                    .map(HeaderName::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                HeaderValue::from_str(&joined).ok()
            }
        };

        let headers = res.headers_mut();
        if let Ok(value) = HeaderValue::from_str(&methods) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, value);
        }
        if let Some(value) = allow_headers {
            headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, value);
        }
        if let Some(max_age) = self.max_age {
            headers.insert(
                header::ACCESS_CONTROL_MAX_AGE,
                HeaderValue::from(max_age.as_secs()),
            );
        }
        res
    }
}

impl Middleware for Cors {
    fn handle(&self, ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        let Some(origin) = ctx.request().headers().get(header::ORIGIN).cloned() else {
            return Box::pin(next.run(ctx));
        };

        let is_preflight = ctx.request().method() == Method::OPTIONS
            && ctx
                .request()
                .headers()
                .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
        if is_preflight {
            let res = self.preflight(&ctx, &origin);
            return Box::pin(async move { res });
        }

        let allow_origin = self.allow_origin_value(&origin);
        let credentials = self.credentials;
        let expose = (!self.expose.is_empty())
            .then(|| {
                let joined = self
                    .expose
                    .iter()
                    .map(HeaderName::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                HeaderValue::from_str(&joined).ok()
            })
            .flatten();

        Box::pin(async move {
            let mut res = next.run(ctx).await;
            let headers = res.headers_mut();
            headers.append(header::VARY, HeaderValue::from_static("Origin"));
            if let Some(allow_origin) = allow_origin {
                headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, allow_origin);
                if credentials {
                    headers.insert(
                        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                        HeaderValue::from_static("true"),
                    );
                }
                if let Some(expose) = expose {
                    headers.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, expose);
                }
            }
            res
        })
    }
}
