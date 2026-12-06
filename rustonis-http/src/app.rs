//! Compiled application: route tree + middleware chains, shared by the
//! network server and the in-memory `TestClient`.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    panic::AssertUnwindSafe,
    sync::Arc,
    time::Duration,
};

use futures_util::FutureExt;
use http::{header, HeaderMap, HeaderValue, Method};
use rustonis_core::Container;

use crate::{
    body::{self, RequestBody},
    context::{HttpContext, RouteInfo},
    error::AppError,
    exception::{ErrorContext, ExceptionHandler},
    guard::Guarded,
    handler::{BoxFuture, Handler, SharedHandler},
    middleware::{Next, SharedMiddleware},
    response::{IntoResponse, Response},
    router::Router,
    tree::{Lookup, RouteTree},
};

/// Server settings, with conservative defaults.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Maximum request body size read by `ctx.body_bytes()` / `ctx.json()`. Default: 1 MiB.
    pub body_limit: usize,
    /// Proxies whose `X-Forwarded-For` header is trusted. Default: none.
    pub trusted_proxies: Vec<IpAddr>,
    /// Time allowed to receive the request headers (slowloris protection). Default: 30 s.
    pub header_read_timeout: Duration,
    /// Time given to in-flight requests on shutdown. Default: 30 s.
    pub shutdown_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            body_limit: 1024 * 1024,
            trusted_proxies: Vec::new(),
            header_read_timeout: Duration::from_secs(30),
            shutdown_timeout: Duration::from_secs(30),
        }
    }
}

struct CompiledRoute {
    info: RouteInfo,
    chain: Arc<[SharedMiddleware]>,
    handler: SharedHandler,
}

/// Matches the route, then runs its group and route middleware and its handler.
struct Dispatcher {
    tree: RouteTree,
    routes: Vec<CompiledRoute>,
}

impl Handler for Dispatcher {
    fn call(&self, mut ctx: HttpContext) -> BoxFuture<Response> {
        let method = ctx.request().method().clone();
        let path = ctx.request().path().to_owned();

        match self.tree.lookup(&method, &path) {
            Lookup::Found { route, params } => {
                let route = &self.routes[route];
                ctx.set_route(route.info.clone(), params);
                let next = Next::new(Arc::clone(&route.chain), Arc::clone(&route.handler));
                Box::pin(next.run(ctx))
            }
            Lookup::MethodNotAllowed { allowed } => {
                let mut res = AppError::method_not_allowed(&method, &path).into_response();
                let allow = allowed
                    .iter()
                    .map(Method::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                if let Ok(value) = HeaderValue::from_str(&allow) {
                    res.headers_mut().insert(header::ALLOW, value);
                }
                Box::pin(async move { res })
            }
            Lookup::NotFound => {
                let res = AppError::route_not_found(&method, &path).into_response();
                Box::pin(async move { res })
            }
        }
    }
}

pub(crate) struct App {
    global: Arc<[SharedMiddleware]>,
    dispatcher: SharedHandler,
    container: Option<Arc<Container>>,
    exception_handler: Arc<dyn ExceptionHandler>,
    pub(crate) config: ServerConfig,
}

impl App {
    /// Compiles the routes. Fails with a readable message on conflicting routes.
    pub(crate) fn build(
        router: Router,
        global: Vec<SharedMiddleware>,
        container: Option<Arc<Container>>,
        exception_handler: Arc<dyn ExceptionHandler>,
        config: ServerConfig,
    ) -> Result<Self, String> {
        let mut tree = RouteTree::default();
        let mut routes = Vec::new();

        for (index, def) in router.into_routes().into_iter().enumerate() {
            tree.insert(&def.method, &def.pattern, index)?;

            let guards = def.all_guards();
            let handler: SharedHandler = if guards.is_empty() {
                Arc::clone(&def.handler)
            } else {
                Arc::new(Guarded {
                    guards: guards.into(),
                    handler: Arc::clone(&def.handler),
                })
            };

            routes.push(CompiledRoute {
                info: RouteInfo {
                    pattern: def.pattern.as_str().into(),
                    meta: Arc::new(def.meta.clone()),
                },
                chain: def.chain().into(),
                handler,
            });
        }

        Ok(Self {
            global: global.into(),
            dispatcher: Arc::new(Dispatcher { tree, routes }),
            container,
            exception_handler,
            config,
        })
    }

    /// Runs one request through the whole pipeline. Never fails: errors and
    /// panics become HTTP responses.
    pub(crate) async fn handle(
        &self,
        req: http::Request<RequestBody>,
        peer: Option<SocketAddr>,
    ) -> Response {
        let (parts, body) = req.into_parts();
        let is_head = parts.method == Method::HEAD;
        let ip = client_ip(&parts.headers, peer, &self.config.trusted_proxies);
        let error_ctx = ErrorContext {
            method: parts.method.clone(),
            path: parts.uri.path().to_owned(),
            ip,
        };
        let ctx = HttpContext::new(
            parts,
            body,
            peer,
            ip,
            self.container.clone(),
            self.config.body_limit,
        );

        let next = Next::new(Arc::clone(&self.global), Arc::clone(&self.dispatcher));
        let mut response = match AssertUnwindSafe(next.run(ctx)).catch_unwind().await {
            Ok(response) => response,
            Err(panic) => {
                let detail = panic
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_owned());
                AppError::from(anyhow::anyhow!("handler panicked: {detail}")).into_response()
            }
        };

        if let Some(error) = response.extensions_mut().remove::<AppError>() {
            response = self.handle_error(error, &error_ctx, response);
        }

        if is_head {
            *response.body_mut() = body::empty();
        }
        response
    }

    /// Reports the error, renders it with the exception handler, and keeps the
    /// headers that middleware added to the original response (CORS, `Allow`,
    /// `Retry-After`…) unless the rendered response sets them itself.
    fn handle_error(&self, error: AppError, ctx: &ErrorContext, original: Response) -> Response {
        let handler = &self.exception_handler;
        let rendered = AssertUnwindSafe(|| {
            handler.report(&error, ctx);
            handler.render(&error, ctx)
        });
        let mut rendered = match std::panic::catch_unwind(rendered) {
            Ok(response) => response,
            Err(_) => {
                tracing::error!("exception handler panicked, using the default rendering");
                error.to_json_response(false)
            }
        };

        let set_by_renderer: Vec<_> = rendered.headers().keys().cloned().collect();
        for (name, value) in original.headers() {
            if name == header::CONTENT_TYPE
                || name == header::CONTENT_LENGTH
                || set_by_renderer.contains(name)
            {
                continue;
            }
            rendered.headers_mut().append(name.clone(), value.clone());
        }
        rendered
    }
}

/// Client IP: the socket peer, unless the peer is a trusted proxy, in which case
/// the right-most untrusted address of `X-Forwarded-For` is used.
fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>, trusted: &[IpAddr]) -> IpAddr {
    let peer_ip = match peer {
        Some(addr) => addr.ip().to_canonical(),
        None => return IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    };
    if !trusted.contains(&peer_ip) {
        return peer_ip;
    }

    let forwarded: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
        .collect();

    forwarded
        .iter()
        .rev()
        .find(|ip| !trusted.contains(ip))
        .or(forwarded.first())
        .copied()
        .unwrap_or(peer_ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(xff: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", xff.parse().unwrap());
        h
    }

    fn addr(ip: &str) -> Option<SocketAddr> {
        Some(SocketAddr::new(ip.parse().unwrap(), 4000))
    }

    #[test]
    fn untrusted_peer_ignores_forwarded_header() {
        let ip = client_ip(&headers("9.9.9.9"), addr("1.2.3.4"), &[]);
        assert_eq!(ip, "1.2.3.4".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn trusted_proxy_uses_rightmost_untrusted_address() {
        let trusted = ["10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap()];
        let ip = client_ip(
            &headers("6.6.6.6, 5.5.5.5, 10.0.0.2"),
            addr("10.0.0.1"),
            &trusted,
        );
        // 6.6.6.6 could have been forged by the client; 5.5.5.5 is what our proxy saw.
        assert_eq!(ip, "5.5.5.5".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn ipv4_mapped_peer_is_canonicalized() {
        let ip = client_ip(&HeaderMap::new(), addr("::ffff:1.2.3.4"), &[]);
        assert_eq!(ip, "1.2.3.4".parse::<IpAddr>().unwrap());
    }
}
