use std::{convert::Infallible, future::Future, net::IpAddr, sync::Arc, time::Duration};

use hyper::{body::Incoming, service::service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto, graceful::GracefulShutdown},
};
use rustonis_core::Container;
use tokio::net::TcpListener;

use crate::{
    app::{App, ServerConfig},
    body::RequestBody,
    exception::{DefaultExceptionHandler, ExceptionHandler},
    middleware::{Middleware, SharedMiddleware},
    router::Router,
    testing::TestClient,
};

/// Error returned when the server cannot start.
#[derive(Debug)]
pub enum ServerError {
    /// Two routes conflict, or a route pattern is invalid.
    InvalidRoutes(String),
    /// The socket could not be bound.
    Io(std::io::Error),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::InvalidRoutes(msg) => write!(f, "invalid routes: {msg}"),
            ServerError::Io(err) => write!(f, "server I/O error: {err}"),
        }
    }
}

impl std::error::Error for ServerError {}

impl From<std::io::Error> for ServerError {
    fn from(err: std::io::Error) -> Self {
        ServerError::Io(err)
    }
}

/// The Rustonis HTTP server: HTTP/1.1 and HTTP/2 on hyper, graceful shutdown.
///
/// ```rust,ignore
/// let mut router = Router::new();
/// start::routes::register(&mut router);
///
/// HttpServer::new(router)
///     .middleware(log_requests)          // global middleware (start/kernel.rs)
///     .container(container)              // IoC container for ctx.make::<T>()
///     .serve(3333)
///     .await?;
/// ```
pub struct HttpServer {
    router: Router,
    middleware: Vec<SharedMiddleware>,
    container: Option<Arc<Container>>,
    exception_handler: Arc<dyn ExceptionHandler>,
    config: ServerConfig,
}

impl HttpServer {
    pub fn new(router: Router) -> Self {
        Self {
            router,
            middleware: Vec::new(),
            container: None,
            exception_handler: Arc::new(DefaultExceptionHandler::default()),
            config: ServerConfig::default(),
        }
    }

    /// Global middleware, run for every request before routing, in declaration order.
    pub fn middleware(mut self, middleware: impl Middleware) -> Self {
        self.middleware.push(Arc::new(middleware));
        self
    }

    /// Global exception handler: reports and renders every error response.
    /// Default: [`DefaultExceptionHandler`] (JSON, no internal detail).
    pub fn exception_handler(mut self, handler: impl ExceptionHandler) -> Self {
        self.exception_handler = Arc::new(handler);
        self
    }

    /// IoC container used by `ctx.make::<T>()`.
    pub fn container(mut self, container: Arc<Container>) -> Self {
        self.container = Some(container);
        self
    }

    /// Maximum request body size, in bytes (default 1 MiB).
    pub fn body_limit(mut self, bytes: usize) -> Self {
        self.config.body_limit = bytes;
        self
    }

    /// Reverse proxies allowed to set `X-Forwarded-For` (default: none).
    pub fn trusted_proxies(mut self, proxies: impl IntoIterator<Item = IpAddr>) -> Self {
        self.config.trusted_proxies = proxies.into_iter().map(|ip| ip.to_canonical()).collect();
        self
    }

    /// Time allowed to receive request headers (default 30 s).
    pub fn header_read_timeout(mut self, timeout: Duration) -> Self {
        self.config.header_read_timeout = timeout;
        self
    }

    /// Time given to in-flight requests on shutdown (default 30 s).
    pub fn shutdown_timeout(mut self, timeout: Duration) -> Self {
        self.config.shutdown_timeout = timeout;
        self
    }

    fn build(self) -> Result<App, ServerError> {
        App::build(
            self.router,
            self.middleware,
            self.container,
            self.exception_handler,
            self.config,
        )
        .map_err(ServerError::InvalidRoutes)
    }

    /// In-memory client running requests through the full pipeline, without a socket.
    ///
    /// # Panics
    /// If the routes are invalid (same check as at server start).
    pub fn test_client(self) -> TestClient {
        match self.build() {
            Ok(app) => TestClient::new(Arc::new(app)),
            Err(err) => panic!("{err}"),
        }
    }

    /// Listens on `0.0.0.0:<port>` until Ctrl-C / SIGTERM, then drains in-flight requests.
    pub async fn serve(self, port: u16) -> Result<(), ServerError> {
        let listener = TcpListener::bind(("0.0.0.0", port)).await?;
        self.serve_with_shutdown(listener, shutdown_signal()).await
    }

    /// Serves on an existing listener until `signal` completes.
    pub async fn serve_with_shutdown(
        self,
        listener: TcpListener,
        signal: impl Future<Output = ()>,
    ) -> Result<(), ServerError> {
        let app = Arc::new(self.build()?);
        let shutdown_timeout = app.config.shutdown_timeout;

        let mut builder = auto::Builder::new(TokioExecutor::new());
        builder
            .http1()
            .timer(TokioTimer::new())
            .header_read_timeout(app.config.header_read_timeout);

        let graceful = GracefulShutdown::new();
        tracing::info!(
            "🦀 Rustonis server listening on http://{}",
            listener.local_addr()?
        );

        tokio::pin!(signal);
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, peer) = match accepted {
                        Ok(conn) => conn,
                        Err(err) => {
                            // e.g. too many open files: back off instead of spinning.
                            tracing::warn!(error = %err, "failed to accept connection");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };

                    let app = Arc::clone(&app);
                    let service = service_fn(move |req: hyper::Request<Incoming>| {
                        let app = Arc::clone(&app);
                        async move {
                            let req = req.map(RequestBody::Incoming);
                            Ok::<_, Infallible>(app.handle(req, Some(peer)).await)
                        }
                    });

                    let conn = builder
                        .serve_connection_with_upgrades(TokioIo::new(stream), service)
                        .into_owned();
                    let conn = graceful.watch(conn);
                    tokio::spawn(async move {
                        if let Err(err) = conn.await {
                            tracing::debug!(error = %err, %peer, "connection closed with error");
                        }
                    });
                }
                _ = &mut signal => {
                    tracing::info!("shutdown signal received, draining connections");
                    break;
                }
            }
        }

        drop(listener);
        tokio::select! {
            _ = graceful.shutdown() => tracing::info!("all connections closed"),
            _ = tokio::time::sleep(shutdown_timeout) => {
                tracing::warn!("shutdown timeout reached, closing remaining connections");
            }
        }
        Ok(())
    }
}

/// Resolves on Ctrl-C, or SIGTERM on Unix.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "cannot listen for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => ctrl_c.await,
        }
    }

    #[cfg(not(unix))]
    ctrl_c.await;
}
