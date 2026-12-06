//! End-to-end tests of the HTTP pipeline through the in-memory `TestClient`.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use rustonis_core::Container;
use rustonis_http::prelude::*;
use rustonis_http::TestClient;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

fn client(define: impl FnOnce(&mut Router)) -> TestClient {
    let mut router = Router::new();
    define(&mut router);
    HttpServer::new(router).test_client()
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct User {
    id: u64,
    name: String,
}

// ─── Routing ──────────────────────────────────────────────────────────────────

#[tokio::test]
async fn get_route_returns_200_and_body() {
    let c = client(|r| {
        r.get("/", |_ctx: HttpContext| async { "Hello Rustonis" });
    });
    let res = c.get("/").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text(), "Hello Rustonis");
    assert_eq!(
        res.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
}

#[tokio::test]
async fn unknown_route_returns_404_with_code() {
    let c = client(|r| {
        r.get("/", |_ctx: HttpContext| async { "ok" });
    });
    let res = c.get("/missing").send().await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body: Value = res.json();
    assert_eq!(body["code"], "E_ROUTE_NOT_FOUND");
    assert_eq!(body["message"], "Cannot GET /missing");
}

#[tokio::test]
async fn wrong_method_returns_405_with_allow_header() {
    let c = client(|r| {
        r.get("/users", |_ctx: HttpContext| async { "list" });
        r.post("/users", |_ctx: HttpContext| async { "create" });
    });
    let res = c.delete("/users").send().await;
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(res.header("allow"), Some("GET, HEAD, POST"));
}

#[tokio::test]
async fn head_is_served_by_get_without_body() {
    let c = client(|r| {
        r.get("/", |_ctx: HttpContext| async { "body" });
    });
    let res = c.request(Method::HEAD, "/").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.bytes().is_empty());
}

#[tokio::test]
async fn groups_prefix_their_routes() {
    let c = client(|r| {
        r.group("/api/v1", |r| {
            r.get("/status", |_ctx: HttpContext| async { "up" });
        });
    });
    assert_eq!(c.get("/api/v1/status").send().await.text(), "up");
    assert_eq!(
        c.get("/status").send().await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn merge_combines_routers() {
    let mut users = Router::new();
    users.get("/users", |_ctx: HttpContext| async { "users" });
    let c = client(|r| {
        r.get("/", |_ctx: HttpContext| async { "home" });
        r.merge(users);
    });
    assert_eq!(c.get("/users").send().await.text(), "users");
    assert_eq!(c.get("/").send().await.text(), "home");
}

#[test]
#[should_panic(expected = "duplicate route GET `/users`")]
fn conflicting_routes_fail_at_build_time() {
    client(|r| {
        r.get("/users", |_ctx: HttpContext| async { "a" });
        r.get("/users/", |_ctx: HttpContext| async { "b" });
    });
}

// ─── Context ──────────────────────────────────────────────────────────────────

#[tokio::test]
async fn typed_route_params() {
    let c = client(|r| {
        r.get("/users/{id}", |ctx: HttpContext| async move {
            let id: u64 = ctx.param("id")?;
            Ok::<_, AppError>(JsonResponse::ok(User {
                id,
                name: "Alice".into(),
            }))
        });
    });

    let res = c.get("/users/42").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.json::<User>(),
        User {
            id: 42,
            name: "Alice".into()
        }
    );

    let res = c.get("/users/abc").send().await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn query_string_is_deserialized() {
    #[derive(Deserialize)]
    struct Page {
        page: u32,
        per_page: Option<u32>,
    }
    let c = client(|r| {
        r.get("/items", |ctx: HttpContext| async move {
            let q: Page = ctx.query()?;
            Ok::<_, AppError>(format!("{}:{}", q.page, q.per_page.unwrap_or(20)))
        });
    });
    assert_eq!(c.get("/items?page=3").send().await.text(), "3:20");
    assert_eq!(
        c.get("/items?page=x").send().await.status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn json_body_is_read_and_created_returns_201() {
    let c = client(|r| {
        r.post("/users", |mut ctx: HttpContext| async move {
            let user: User = ctx.json().await?;
            Ok::<_, AppError>(JsonResponse::created(user))
        });
    });

    let res = c
        .post("/users")
        .json(&json!({ "id": 1, "name": "Bob" }))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(res.json::<User>().name, "Bob");

    let res = c.post("/users").body("{not json").send().await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn body_over_limit_returns_413() {
    let mut router = Router::new();
    router.post("/upload", |mut ctx: HttpContext| async move {
        let bytes = ctx.body_bytes().await?;
        Ok::<_, AppError>(bytes.len().to_string())
    });
    let c = HttpServer::new(router).body_limit(8).test_client();

    assert_eq!(c.post("/upload").body("12345678").send().await.text(), "8");
    let res = c.post("/upload").body("123456789").send().await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn services_are_resolved_from_the_container() {
    struct Greeter;
    impl Greeter {
        fn greet(&self) -> &'static str {
            "hello from the container"
        }
    }

    let mut container = Container::new();
    container.instance(Arc::new(Greeter));

    let mut router = Router::new();
    router.get("/greet", |ctx: HttpContext| async move {
        let greeter = ctx.make::<Greeter>().await?;
        Ok::<_, AppError>(greeter.greet())
    });
    let c = HttpServer::new(router)
        .container(Arc::new(container))
        .test_client();

    assert_eq!(
        c.get("/greet").send().await.text(),
        "hello from the container"
    );
}

// ─── Responses & errors ───────────────────────────────────────────────────────

#[tokio::test]
async fn no_content_returns_204() {
    let c = client(|r| {
        r.delete("/users/{id}", |_ctx: HttpContext| async { NoContent });
    });
    let res = c.delete("/users/1").send().await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(res.bytes().is_empty());
}

#[tokio::test]
async fn app_errors_have_status_code_and_message() {
    let c = client(|r| {
        r.get("/401", |_ctx: HttpContext| async {
            Err::<(), _>(AppError::unauthorized("Login required"))
        });
        r.get("/422", |_ctx: HttpContext| async {
            let mut errors = HashMap::new();
            errors.insert("email".to_string(), vec!["Invalid email".to_string()]);
            Err::<(), _>(AppError::validation("Validation failed", errors))
        });
    });

    let res = c.get("/401").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let body: Value = res.json();
    assert_eq!(body["code"], "E_UNAUTHORIZED_ACCESS");
    assert_eq!(body["message"], "Login required");

    let res = c.get("/422").send().await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert_eq!(body["code"], "E_VALIDATION_FAILURE");
    assert_eq!(body["errors"]["email"][0], "Invalid email");
}

#[tokio::test]
async fn internal_error_detail_is_not_sent_to_the_client() {
    let c = client(|r| {
        r.get("/boom", |_ctx: HttpContext| async {
            Err::<(), AppError>(anyhow::anyhow!("password=hunter2 in connection string").into())
        });
    });
    let res = c.get("/boom").send().await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!res.text().contains("hunter2"));
}

#[tokio::test]
async fn panicking_handler_returns_500() {
    let c = client(|r| {
        r.get("/panic", |_ctx: HttpContext| async {
            if true {
                panic!("secret panic detail");
            }
            "unreachable"
        });
    });
    let res = c.get("/panic").send().await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!res.text().contains("secret"));
}

// ─── Middleware ───────────────────────────────────────────────────────────────

fn recorder(log: &Arc<Mutex<Vec<String>>>, name: &'static str) -> impl Middleware {
    let log = Arc::clone(log);
    move |ctx: HttpContext, next: Next| {
        let log = Arc::clone(&log);
        async move {
            log.lock().unwrap().push(format!("{name}:before"));
            let res = next.run(ctx).await;
            log.lock().unwrap().push(format!("{name}:after"));
            res
        }
    }
}

#[tokio::test]
async fn middleware_runs_global_then_group_then_route() {
    let log = Arc::new(Mutex::new(Vec::new()));

    let mut router = Router::new();
    router
        .group("/api", |r| {
            r.group("/v1", |r| {
                r.get("/ping", |_ctx: HttpContext| async { "pong" })
                    .middleware(recorder(&log, "route"));
            })
            .middleware(recorder(&log, "inner"));
        })
        .middleware(recorder(&log, "outer-1"))
        .middleware(recorder(&log, "outer-2"));

    let c = HttpServer::new(router)
        .middleware(recorder(&log, "global"))
        .test_client();

    assert_eq!(c.get("/api/v1/ping").send().await.text(), "pong");
    assert_eq!(
        *log.lock().unwrap(),
        [
            "global:before",
            "outer-1:before",
            "outer-2:before",
            "inner:before",
            "route:before",
            "route:after",
            "inner:after",
            "outer-2:after",
            "outer-1:after",
            "global:after",
        ]
    );
}

#[tokio::test]
async fn middleware_can_short_circuit() {
    async fn require_token(ctx: HttpContext, next: Next) -> Response {
        match ctx.request().header("authorization") {
            Some("Bearer ok") => next.run(ctx).await,
            _ => AppError::unauthorized("Missing token").into_response(),
        }
    }

    let c = client(|r| {
        r.get("/secret", |_ctx: HttpContext| async { "42" })
            .middleware(require_token);
    });
    assert_eq!(
        c.get("/secret").send().await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        c.get("/secret")
            .header("authorization", "Bearer ok")
            .send()
            .await
            .text(),
        "42"
    );
}

#[tokio::test]
async fn global_middleware_sees_unmatched_requests_and_route_is_set_after_routing() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_mw = Arc::clone(&seen);

    let mut router = Router::new();
    router.get("/users/{id}", |ctx: HttpContext| async move {
        ctx.route()
            .map(|r| r.pattern.to_string())
            .unwrap_or_default()
    });
    let c = HttpServer::new(router)
        .middleware(move |ctx: HttpContext, next: Next| {
            let seen = Arc::clone(&seen_mw);
            async move {
                seen.lock().unwrap().push(ctx.request().path().to_owned());
                next.run(ctx).await
            }
        })
        .test_client();

    assert_eq!(c.get("/users/7").send().await.text(), "/users/{id}");
    assert_eq!(c.get("/nope").send().await.status(), StatusCode::NOT_FOUND);
    assert_eq!(*seen.lock().unwrap(), ["/users/7", "/nope"]);
}

// ─── Rate limiting & client IP ────────────────────────────────────────────────

#[tokio::test]
async fn rate_limit_returns_429_with_retry_after() {
    let c = client(|r| {
        r.get("/api", |_ctx: HttpContext| async { "ok" })
            .middleware(RateLimit::new(2, Duration::from_secs(60)));
    });
    let ip = "1.2.3.4".parse().unwrap();
    for _ in 0..2 {
        assert_eq!(
            c.get("/api").peer_ip(ip).send().await.status(),
            StatusCode::OK
        );
    }
    let res = c.get("/api").peer_ip(ip).send().await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(res.header("retry-after"), Some("60"));
    assert_eq!(res.json::<Value>()["code"], "E_TOO_MANY_REQUESTS");

    // Another client is unaffected.
    let other = "5.6.7.8".parse().unwrap();
    assert_eq!(
        c.get("/api").peer_ip(other).send().await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn forged_forwarded_header_does_not_bypass_rate_limit() {
    let c = client(|r| {
        r.get("/api", |_ctx: HttpContext| async { "ok" })
            .middleware(RateLimit::new(1, Duration::from_secs(60)));
    });
    let attacker = "6.6.6.6".parse().unwrap();
    assert_eq!(
        c.get("/api").peer_ip(attacker).send().await.status(),
        StatusCode::OK
    );
    let res = c
        .get("/api")
        .peer_ip(attacker)
        .header("x-forwarded-for", "9.9.9.9")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn forwarded_ip_is_used_behind_a_trusted_proxy() {
    let mut router = Router::new();
    router.get("/ip", |ctx: HttpContext| async move {
        ctx.request().ip().to_string()
    });
    let proxy = "10.0.0.1".parse().unwrap();
    let c = HttpServer::new(router)
        .trusted_proxies([proxy])
        .test_client();

    let res = c
        .get("/ip")
        .peer_ip(proxy)
        .header("x-forwarded-for", "203.0.113.7")
        .send()
        .await;
    assert_eq!(res.text(), "203.0.113.7");
}

// ─── Real socket ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn serves_over_tcp_and_shuts_down_gracefully() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut router = Router::new();
    router.get("/", |_ctx: HttpContext| async { "over tcp" });

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();

    let server = tokio::spawn(
        HttpServer::new(router)
            .shutdown_timeout(Duration::from_secs(2))
            .serve_with_shutdown(listener, async {
                let _ = stop_rx.await;
            }),
    );

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    assert!(raw.starts_with("HTTP/1.1 200 OK"), "{raw}");
    assert!(raw.ends_with("over tcp"), "{raw}");

    stop_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("server stopped in time")
        .unwrap()
        .unwrap();
}
