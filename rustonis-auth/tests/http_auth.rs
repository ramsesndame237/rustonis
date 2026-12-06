//! `JwtAuth`, `ctx.auth()` and role guards through the real HTTP pipeline.

use jsonwebtoken::Algorithm;
use rustonis_auth::prelude::*;
use rustonis_http::prelude::*;
use rustonis_http::TestClient;
use serde_json::Value;

const SECRET: &str = "test-secret-key-that-is-long-enough-for-hs256";

fn config() -> JwtConfig {
    JwtConfig::new(SECRET, 3600, Algorithm::HS256)
}

fn token(role: Option<&str>) -> String {
    format!("Bearer {}", config().issue("user-42", role).unwrap())
}

fn client() -> TestClient {
    let jwt = JwtAuth::new(config());
    let mut router = Router::new();

    router
        .group("/api", |r| {
            r.get("/me", |ctx: HttpContext| async move {
                let user = ctx.auth().user()?;
                Ok::<_, AppError>(user.sub.clone())
            });
            r.delete("/users/{id}", |_ctx: HttpContext| async { NoContent })
                .guard(require_role("admin"));
        })
        .middleware(jwt.clone());

    router
        .group("/admin", |r| {
            r.get("/stats", |_ctx: HttpContext| async { "stats" });
            r.post("/reset", |_ctx: HttpContext| async { "reset" })
                .meta(Roles(&["superadmin"]));
        })
        .middleware(jwt.clone())
        .meta(Roles(&["admin", "superadmin"]))
        .guard(roles_guard);

    router
        .get("/feed", |ctx: HttpContext| async move {
            match ctx.auth().user() {
                Ok(user) => format!("feed for {}", user.sub),
                Err(_) => "public feed".to_owned(),
            }
        })
        .middleware(jwt.optional());

    HttpServer::new(router).test_client()
}

fn code(res: &rustonis_http::TestResponse) -> String {
    res.json::<Value>()["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn valid_token_authenticates_the_user() {
    let res = client()
        .get("/api/me")
        .header("authorization", &token(None))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text(), "user-42");
}

#[tokio::test]
async fn missing_malformed_or_forged_tokens_are_rejected() {
    let c = client();

    let res = c.get("/api/me").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(code(&res), "E_UNAUTHORIZED_ACCESS");

    let res = c
        .get("/api/me")
        .header("authorization", "Basic abc")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let forged = JwtConfig::new(
        "another-secret-that-is-also-long-enough",
        3600,
        Algorithm::HS256,
    )
    .issue("user-42", Some("admin"))
    .unwrap();
    let res = c
        .get("/api/me")
        .header("authorization", &format!("Bearer {forged}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    // The JWT library's error detail is not sent to the client.
    assert_eq!(res.json::<Value>()["message"], "Invalid or expired token");
}

#[tokio::test]
async fn expired_token_is_rejected() {
    let mut claims = Claims::new("user-42", Option::<String>::None, 0);
    claims.exp -= 3600; // beyond the 60 s leeway
    let expired = config().sign(&claims).unwrap();
    let res = client()
        .get("/api/me")
        .header("authorization", &format!("Bearer {expired}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn require_role_guard_returns_403_without_the_role() {
    let c = client();
    let res = c
        .delete("/api/users/1")
        .header("authorization", &token(Some("editor")))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(code(&res), "E_FORBIDDEN");

    let res = c
        .delete("/api/users/1")
        .header("authorization", &token(Some("admin")))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn roles_metadata_is_enforced_with_route_override() {
    let c = client();
    let admin = token(Some("admin"));

    let res = c
        .get("/admin/stats")
        .header("authorization", &admin)
        .send()
        .await;
    assert_eq!(res.text(), "stats");

    let res = c
        .post("/admin/reset")
        .header("authorization", &admin)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = c
        .post("/admin/reset")
        .header("authorization", &token(Some("superadmin")))
        .send()
        .await;
    assert_eq!(res.text(), "reset");
}

#[tokio::test]
async fn optional_auth_allows_anonymous_and_ignores_bad_tokens() {
    let c = client();
    assert_eq!(c.get("/feed").send().await.text(), "public feed");
    assert_eq!(
        c.get("/feed")
            .header("authorization", "Bearer not-a-jwt")
            .send()
            .await
            .text(),
        "public feed"
    );
    assert_eq!(
        c.get("/feed")
            .header("authorization", &token(None))
            .send()
            .await
            .text(),
        "feed for user-42"
    );
}

#[test]
fn short_secret_is_refused_from_env() {
    // Only this test touches JWT_* variables in this test binary.
    std::env::set_var("JWT_SECRET", "too-short");
    let err = JwtConfig::from_env().unwrap_err();
    assert!(err.to_string().contains("at least 32 bytes"), "{err}");

    std::env::set_var("JWT_SECRET", SECRET);
    assert!(JwtConfig::from_env().is_ok());
    std::env::remove_var("JWT_SECRET");
}
