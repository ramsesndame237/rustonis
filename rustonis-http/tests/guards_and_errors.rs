//! Guards, route metadata, exception handler and built-in middleware.

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use rustonis_http::prelude::*;
use rustonis_http::{DefaultExceptionHandler, TestClient};
use serde_json::Value;

fn client(define: impl FnOnce(&mut Router)) -> TestClient {
    let mut router = Router::new();
    define(&mut router);
    HttpServer::new(router).test_client()
}

// ─── Guards & metadata ────────────────────────────────────────────────────────

#[derive(Clone)]
struct Roles(&'static [&'static str]);

/// Simulates an authenticated user, set by a middleware from a header.
#[derive(Clone)]
struct CurrentUser {
    roles: Vec<String>,
}

async fn fake_auth(mut ctx: HttpContext, next: Next) -> Response {
    if let Some(roles) = ctx.request().header("x-roles").map(str::to_owned) {
        ctx.extensions_mut().insert(CurrentUser {
            roles: roles.split(',').map(str::to_owned).collect(),
        });
    }
    next.run(ctx).await
}

fn roles_guard(ctx: &HttpContext) -> Result<(), AppError> {
    let Some(Roles(required)) = ctx.route().and_then(|r| r.meta::<Roles>()) else {
        return Ok(());
    };
    let user = ctx
        .extensions()
        .get::<CurrentUser>()
        .ok_or_else(|| AppError::unauthorized("Login required"))?;
    if required.iter().any(|r| user.roles.iter().any(|u| u == r)) {
        Ok(())
    } else {
        Err(AppError::forbidden("Insufficient role"))
    }
}

fn admin_client(calls: &Arc<AtomicUsize>) -> TestClient {
    let calls = Arc::clone(calls);
    let mut router = Router::new();
    router
        .group("/admin", move |r| {
            let c = Arc::clone(&calls);
            r.get("/stats", move |_ctx: HttpContext| {
                c.fetch_add(1, Ordering::SeqCst);
                async { "stats" }
            });
            r.delete("/users/{id}", |_ctx: HttpContext| async { NoContent })
                .meta(Roles(&["superadmin"]));
            r.get("/public", |_ctx: HttpContext| async { "public" })
                .meta(Roles(&[]));
        })
        .middleware(fake_auth)
        .meta(Roles(&["admin", "superadmin"]))
        .guard(roles_guard);
    router.get("/open", |_ctx: HttpContext| async { "open" });
    HttpServer::new(router).test_client()
}

#[tokio::test]
async fn guard_refuses_and_handler_is_not_called() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = admin_client(&calls);

    let res = c.get("/admin/stats").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(res.json::<Value>()["code"], "E_UNAUTHORIZED_ACCESS");

    let res = c
        .get("/admin/stats")
        .header("x-roles", "editor")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let res = c
        .get("/admin/stats")
        .header("x-roles", "admin")
        .send()
        .await;
    assert_eq!(res.text(), "stats");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn route_metadata_overrides_group_metadata() {
    let c = admin_client(&Arc::new(AtomicUsize::new(0)));

    // Group says admin is enough, the route requires superadmin.
    let res = c
        .delete("/admin/users/1")
        .header("x-roles", "admin")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = c
        .delete("/admin/users/1")
        .header("x-roles", "superadmin")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn routes_outside_the_group_are_not_guarded() {
    let c = admin_client(&Arc::new(AtomicUsize::new(0)));
    assert_eq!(c.get("/open").send().await.text(), "open");
}

#[tokio::test]
async fn guards_run_in_order_group_first_and_stop_at_first_refusal() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let guard = |name: &'static str, allow: bool| {
        let log = Arc::clone(&log);
        move |_ctx: &HttpContext| {
            log.lock().unwrap().push(name);
            if allow {
                Ok(())
            } else {
                Err(AppError::forbidden(name))
            }
        }
    };

    let mut router = Router::new();
    router
        .group("/a", |r| {
            r.get("/b", |_ctx: HttpContext| async { "ok" })
                .guard(guard("route-1", false))
                .guard(guard("route-2", true));
        })
        .guard(guard("group", true));
    let c = HttpServer::new(router).test_client();

    let res = c.get("/a/b").send().await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(res.json::<Value>()["message"], "route-1");
    assert_eq!(*log.lock().unwrap(), ["group", "route-1"]);
}

struct ApiKeyGuard {
    valid_key: &'static str,
}

impl Guard for ApiKeyGuard {
    fn check<'a>(&'a self, ctx: &'a HttpContext) -> GuardFuture<'a> {
        Box::pin(async move {
            // Stands in for an async lookup (database, cache…).
            tokio::task::yield_now().await;
            match ctx.request().header("x-api-key") {
                Some(key) if key == self.valid_key => Ok(()),
                _ => Err(AppError::unauthorized("Invalid API key")),
            }
        })
    }
}

#[tokio::test]
async fn async_guard_can_borrow_the_context() {
    let c = client(|r| {
        r.get("/data", |_ctx: HttpContext| async { "data" })
            .guard(ApiKeyGuard {
                valid_key: "s3cret",
            });
    });
    assert_eq!(
        c.get("/data").send().await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        c.get("/data")
            .header("x-api-key", "s3cret")
            .send()
            .await
            .text(),
        "data"
    );
}

// ─── Exception handler ────────────────────────────────────────────────────────

struct HtmlErrors {
    reported: Arc<Mutex<Vec<String>>>,
}

impl ExceptionHandler for HtmlErrors {
    fn report(&self, error: &AppError, ctx: &ErrorContext) {
        self.reported.lock().unwrap().push(format!(
            "{} {} {}",
            ctx.method(),
            ctx.path(),
            error.code()
        ));
    }

    fn render(&self, error: &AppError, _ctx: &ErrorContext) -> Response {
        (error.status(), format!("<h1>{}</h1>", error.message())).into_response()
    }
}

fn html_client(define: impl FnOnce(&mut Router)) -> (TestClient, Arc<Mutex<Vec<String>>>) {
    let reported = Arc::new(Mutex::new(Vec::new()));
    let mut router = Router::new();
    define(&mut router);
    let c = HttpServer::new(router)
        .exception_handler(HtmlErrors {
            reported: Arc::clone(&reported),
        })
        .test_client();
    (c, reported)
}

#[tokio::test]
async fn custom_exception_handler_renders_every_error_source() {
    let (c, reported) = html_client(|r| {
        r.get("/handler", |_ctx: HttpContext| async {
            Err::<(), _>(AppError::not_found("No such user"))
        });
        r.get("/guarded", |_ctx: HttpContext| async { "never" })
            .guard(|_: &HttpContext| Err(AppError::forbidden("Nope")));
        r.get("/panic", |_ctx: HttpContext| async {
            if true {
                panic!("boom");
            }
            "unreachable"
        });
    });

    let res = c.get("/handler").send().await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(res.text(), "<h1>No such user</h1>");

    assert_eq!(c.get("/guarded").send().await.text(), "<h1>Nope</h1>");
    assert_eq!(
        c.get("/missing").send().await.text(),
        "<h1>Cannot GET /missing</h1>"
    );
    let res = c.get("/panic").send().await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.text(), "<h1>Internal Server Error</h1>");

    assert_eq!(
        *reported.lock().unwrap(),
        [
            "GET /handler E_NOT_FOUND",
            "GET /guarded E_FORBIDDEN",
            "GET /missing E_ROUTE_NOT_FOUND",
            "GET /panic E_INTERNAL_SERVER_ERROR",
        ]
    );
}

#[tokio::test]
async fn headers_from_the_original_error_response_are_kept() {
    let (c, _) = html_client(|r| {
        r.get("/users", |_ctx: HttpContext| async { "list" });
        r.get("/limited", |_ctx: HttpContext| async { "ok" })
            .middleware(RateLimit::new(0, Duration::from_secs(30)));
    });

    let res = c.post("/users").send().await;
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(res.header("allow"), Some("GET, HEAD"));
    assert_eq!(
        res.header("content-type"),
        Some("text/plain; charset=utf-8")
    );

    let res = c.get("/limited").send().await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(res.header("retry-after").is_some());
}

#[tokio::test]
async fn debug_mode_exposes_internal_detail_only_when_enabled() {
    let route = |r: &mut Router| {
        r.get("/boom", |_ctx: HttpContext| async {
            Err::<(), AppError>(anyhow::anyhow!("db password=hunter2").into())
        });
    };

    let mut router = Router::new();
    route(&mut router);
    let prod = HttpServer::new(router).test_client();
    assert!(!prod.get("/boom").send().await.text().contains("hunter2"));

    let mut router = Router::new();
    route(&mut router);
    let dev = HttpServer::new(router)
        .exception_handler(DefaultExceptionHandler::new().debug(true))
        .test_client();
    let body: Value = dev.get("/boom").send().await.json();
    assert_eq!(body["detail"], "db password=hunter2");
}

struct PanickingHandler;

impl ExceptionHandler for PanickingHandler {
    fn render(&self, _error: &AppError, _ctx: &ErrorContext) -> Response {
        panic!("bug in the exception handler");
    }
}

#[tokio::test]
async fn panicking_exception_handler_falls_back_to_default_rendering() {
    let mut router = Router::new();
    router.get("/x", |_ctx: HttpContext| async {
        Err::<(), _>(AppError::bad_request("bad"))
    });
    let c = HttpServer::new(router)
        .exception_handler(PanickingHandler)
        .test_client();
    let res = c.get("/x").send().await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(res.json::<Value>()["code"], "E_BAD_REQUEST");
}

// ─── Built-in middleware ──────────────────────────────────────────────────────

#[tokio::test]
async fn timeout_answers_503() {
    let c = client(|r| {
        r.get("/slow", |_ctx: HttpContext| async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            "too late"
        })
        .middleware(Timeout(Duration::from_millis(20)));
        r.get("/fast", |_ctx: HttpContext| async { "fast" })
            .middleware(Timeout(Duration::from_secs(5)));
    });
    let res = c.get("/slow").send().await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.json::<Value>()["code"], "E_REQUEST_TIMEOUT");
    assert_eq!(c.get("/fast").send().await.text(), "fast");
}

#[tokio::test]
async fn body_limit_can_be_raised_per_route() {
    let mut router = Router::new();
    let read_len = |mut ctx: HttpContext| async move {
        Ok::<_, AppError>(ctx.body_bytes().await?.len().to_string())
    };
    router.post("/small", read_len);
    router.post("/upload", read_len).middleware(BodyLimit(64));
    let c = HttpServer::new(router).body_limit(8).test_client();

    let body = "x".repeat(32);
    assert_eq!(
        c.post("/small").body(body.clone()).send().await.status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(c.post("/upload").body(body).send().await.text(), "32");
}

#[tokio::test]
async fn request_logger_passes_responses_through() {
    let mut router = Router::new();
    router.get("/", |_ctx: HttpContext| async { "hi" });
    let c = HttpServer::new(router)
        .middleware(RequestLogger)
        .test_client();
    assert_eq!(c.get("/").send().await.text(), "hi");
    assert_eq!(c.get("/nope").send().await.status(), StatusCode::NOT_FOUND);
}

// ─── CORS ─────────────────────────────────────────────────────────────────────

fn cors_client(cors: Cors) -> TestClient {
    let mut router = Router::new();
    router.get("/api", |_ctx: HttpContext| async { "data" });
    HttpServer::new(router).middleware(cors).test_client()
}

const APP: &str = "https://app.example.com";

#[tokio::test]
async fn cors_without_origin_adds_nothing() {
    let c = cors_client(Cors::new().allow_origin(APP));
    let res = c.get("/api").send().await;
    assert!(res.header("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn cors_allows_listed_origin_only() {
    let c = cors_client(
        Cors::new()
            .allow_origin(APP)
            .allow_credentials(true)
            .expose_headers(["x-total-count"]),
    );

    let res = c.get("/api").header("origin", APP).send().await;
    assert_eq!(res.text(), "data");
    assert_eq!(res.header("access-control-allow-origin"), Some(APP));
    assert_eq!(res.header("access-control-allow-credentials"), Some("true"));
    assert_eq!(
        res.header("access-control-expose-headers"),
        Some("x-total-count")
    );
    assert_eq!(res.header("vary"), Some("Origin"));

    let res = c
        .get("/api")
        .header("origin", "https://evil.example")
        .send()
        .await;
    assert!(res.header("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn cors_answers_preflight_before_routing() {
    let c = cors_client(
        Cors::new()
            .allow_origin(APP)
            .allow_methods([Method::GET, Method::POST])
            .max_age(Duration::from_secs(600)),
    );

    // No OPTIONS route exists: the global CORS middleware answers anyway.
    let res = c
        .request(Method::OPTIONS, "/api")
        .header("origin", APP)
        .header("access-control-request-method", "POST")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(res.header("access-control-allow-origin"), Some(APP));
    assert_eq!(
        res.header("access-control-allow-methods"),
        Some("GET, POST")
    );
    assert_eq!(
        res.header("access-control-allow-headers"),
        Some("content-type, authorization")
    );
    assert_eq!(res.header("access-control-max-age"), Some("600"));

    let res = c
        .request(Method::OPTIONS, "/api")
        .header("origin", "https://evil.example")
        .header("access-control-request-method", "POST")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(res.header("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn permissive_cors_uses_wildcard_and_mirrors_headers() {
    let c = cors_client(Cors::permissive());
    let res = c
        .request(Method::OPTIONS, "/api")
        .header("origin", "https://anywhere.example")
        .header("access-control-request-method", "GET")
        .header("access-control-request-headers", "x-custom, content-type")
        .send()
        .await;
    assert_eq!(res.header("access-control-allow-origin"), Some("*"));
    assert_eq!(
        res.header("access-control-allow-headers"),
        Some("x-custom, content-type")
    );
}

#[tokio::test]
async fn cors_headers_survive_error_responses() {
    let c = cors_client(Cors::new().allow_origin(APP));
    let res = c.get("/missing").header("origin", APP).send().await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(res.header("access-control-allow-origin"), Some(APP));
}

#[test]
#[should_panic(expected = "cannot be combined")]
fn cors_refuses_any_origin_with_credentials() {
    let _ = Cors::new().allow_any_origin().allow_credentials(true);
}

#[test]
#[should_panic(expected = "cannot be combined")]
fn cors_refuses_credentials_then_any_origin() {
    let _ = Cors::new().allow_credentials(true).allow_any_origin();
}
