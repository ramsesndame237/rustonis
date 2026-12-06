use std::{
    any::Any,
    net::{IpAddr, SocketAddr},
    str::FromStr,
    sync::Arc,
};

use bytes::Bytes;
use http::{request::Parts, Extensions, HeaderMap, Method, Uri};
use rustonis_core::Container;
use serde::de::DeserializeOwned;

use crate::{body::RequestBody, error::AppError};

/// Read-only view of the incoming request.
pub struct Request {
    parts: Parts,
    peer: Option<SocketAddr>,
    ip: IpAddr,
}

impl Request {
    pub fn method(&self) -> &Method {
        &self.parts.method
    }

    pub fn uri(&self) -> &Uri {
        &self.parts.uri
    }

    pub fn path(&self) -> &str {
        self.parts.uri.path()
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.parts.headers
    }

    /// Value of a header, if present and valid UTF-8.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.parts.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// Client IP. Comes from the socket; `X-Forwarded-For` is only trusted when
    /// the socket peer is one of the server's `trusted_proxies`.
    pub fn ip(&self) -> IpAddr {
        self.ip
    }

    /// Address of the socket peer (the proxy, when behind one).
    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer
    }
}

/// Information about the route that matched the request.
#[derive(Debug, Clone)]
pub struct RouteInfo {
    /// Route pattern as declared, e.g. `/users/{id}`.
    pub pattern: Arc<str>,
    pub(crate) meta: Arc<Extensions>,
}

impl RouteInfo {
    /// Typed metadata attached with `.meta(value)` on the route or one of its groups.
    pub fn meta<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.meta.get::<T>()
    }
}

/// Everything a handler needs about the current request, in one value
/// (AdonisJS's `ctx`).
///
/// Other crates add capabilities through extension traits on this type
/// (`ctx.validate()` in `rustonis-validator`, `ctx.auth()` in `rustonis-auth`).
pub struct HttpContext {
    request: Request,
    body: RequestBody,
    params: Vec<(Arc<str>, String)>,
    route: Option<RouteInfo>,
    container: Option<Arc<Container>>,
    body_limit: usize,
}

impl HttpContext {
    pub(crate) fn new(
        parts: Parts,
        body: RequestBody,
        peer: Option<SocketAddr>,
        ip: IpAddr,
        container: Option<Arc<Container>>,
        body_limit: usize,
    ) -> Self {
        Self {
            request: Request { parts, peer, ip },
            body,
            params: Vec::new(),
            route: None,
            container,
            body_limit,
        }
    }

    pub(crate) fn set_body_limit(&mut self, bytes: usize) {
        self.body_limit = bytes;
    }

    pub(crate) fn set_route(&mut self, route: RouteInfo, params: Vec<(Arc<str>, String)>) {
        self.route = Some(route);
        self.params = params;
    }

    /// The incoming request (method, URI, headers, IP).
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// The matched route, once routing has happened (`None` in global middleware).
    pub fn route(&self) -> Option<&RouteInfo> {
        self.route.as_ref()
    }

    /// Route parameter parsed into `T`. `400` if missing or of the wrong type.
    ///
    /// ```rust,ignore
    /// let id: i64 = ctx.param("id")?;
    /// ```
    pub fn param<T: FromStr>(&self, name: &str) -> Result<T, AppError> {
        let raw = self
            .params
            .iter()
            .find(|(key, _)| &**key == name)
            .map(|(_, value)| value.as_str())
            .ok_or_else(|| AppError::bad_request(format!("Missing route parameter `{name}`")))?;
        raw.parse()
            .map_err(|_| AppError::bad_request(format!("Invalid route parameter `{name}`")))
    }

    /// Raw route parameter, as decoded from the path.
    pub fn param_str(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| &**key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Query string deserialized into `T`. `400` if it does not fit.
    pub fn query<T: DeserializeOwned>(&self) -> Result<T, AppError> {
        let raw = self.request.uri().query().unwrap_or("");
        serde_urlencoded::from_str(raw)
            .map_err(|err| AppError::bad_request(format!("Invalid query string: {err}")))
    }

    /// Reads the whole request body. `413` beyond the server's body limit.
    /// The body can only be read once; later reads return an empty body.
    pub async fn body_bytes(&mut self) -> Result<Bytes, AppError> {
        let body = std::mem::replace(&mut self.body, RequestBody::Taken);
        body.read(self.body_limit).await
    }

    /// Request body deserialized from JSON. `400` if it is not valid JSON for `T`.
    pub async fn json<T: DeserializeOwned>(&mut self) -> Result<T, AppError> {
        let bytes = self.body_bytes().await?;
        serde_json::from_slice(&bytes)
            .map_err(|err| AppError::bad_request(format!("Invalid JSON body: {err}")))
    }

    /// Resolves a service from the IoC container (`500` if it is not bound).
    pub async fn make<T: Any + Send + Sync + 'static>(&self) -> Result<Arc<T>, AppError> {
        let container = self.container.as_ref().ok_or_else(|| {
            AppError::from(anyhow::anyhow!(
                "No container attached to the HTTP server (use HttpServer::container)"
            ))
        })?;
        Ok(container.make::<T>().await?)
    }

    /// Typed storage shared by middleware, guards and handlers for this request.
    pub fn extensions(&self) -> &Extensions {
        &self.request.parts.extensions
    }

    pub fn extensions_mut(&mut self) -> &mut Extensions {
        &mut self.request.parts.extensions
    }
}

// Guards borrow the context across `.await` points: their futures are `Send`
// only if `HttpContext` is `Sync`. Fail to compile if that ever changes.
const _: () = {
    const fn assert_sync<T: Sync>() {}
    assert_sync::<HttpContext>();
};
