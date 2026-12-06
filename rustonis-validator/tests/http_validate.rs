//! `ctx.validate()` / `ctx.validate_query()` through the real HTTP pipeline.

use rustonis_http::prelude::*;
use rustonis_http::TestClient;
use rustonis_validator::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize, Validate)]
struct CreateUser {
    #[validate(email)]
    email: String,

    #[validate(min_length = 8, message = "At least 8 characters")]
    password: String,
}

#[derive(Deserialize, Validate)]
struct Search {
    #[validate(min_length = 2)]
    q: String,
}

fn client() -> TestClient {
    let mut router = Router::new();
    router.post("/users", |mut ctx: HttpContext| async move {
        let input = ctx.validate::<CreateUser>().await?;
        Ok::<_, AppError>(JsonResponse::created(json!({
            "email": input.email,
            "password_len": input.password.len(),
        })))
    });
    router.get("/search", |ctx: HttpContext| async move {
        let search = ctx.validate_query::<Search>()?;
        Ok::<_, AppError>(search.q)
    });
    HttpServer::new(router).test_client()
}

#[tokio::test]
async fn valid_body_reaches_the_handler() {
    let res = client()
        .post("/users")
        .json(&json!({ "email": "alice@example.com", "password": "correct-horse" }))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(res.json::<Value>()["email"], "alice@example.com");
}

#[tokio::test]
async fn invalid_fields_return_422_with_messages() {
    let res = client()
        .post("/users")
        .json(&json!({ "email": "not-an-email", "password": "short" }))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let body: Value = res.json();
    assert_eq!(body["code"], "E_VALIDATION_FAILURE");
    assert!(body["errors"]["email"].is_array());
    assert_eq!(body["errors"]["password"][0], "At least 8 characters");
}

#[tokio::test]
async fn malformed_json_returns_400() {
    let res = client().post("/users").body("{ nope").send().await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(res.json::<Value>()["code"], "E_BAD_REQUEST");

    // Missing field: not valid JSON *for this type*.
    let res = client()
        .post("/users")
        .json(&json!({ "email": "alice@example.com" }))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn query_string_is_validated() {
    assert_eq!(client().get("/search?q=rust").send().await.text(), "rust");

    let res = client().get("/search?q=r").send().await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(res.json::<Value>()["errors"]["q"].is_array());
}
