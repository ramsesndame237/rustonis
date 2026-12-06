//! `ctx.view()` and `HtmlResponse` through the real HTTP pipeline.

use rustonis_http::prelude::*;
use rustonis_views::prelude::*;
use serde::Serialize;

#[derive(Serialize)]
struct Page {
    name: String,
}

fn client() -> rustonis_http::TestClient {
    let mut engine = ViewEngine::default();
    engine
        .add_raw_template("hello.html", "<h1>Hello {{ name }}</h1>")
        .unwrap();
    engine
        .add_raw_template("broken.html", "{{ missing_variable }}")
        .unwrap();
    View::init(engine);

    let mut router = Router::new();
    router.get("/hello/{name}", |ctx: HttpContext| async move {
        let name: String = ctx.param("name")?;
        ctx.view("hello.html", &Page { name })
    });
    router.get("/broken", |ctx: HttpContext| async move {
        ctx.view("broken.html", &Page { name: "x".into() })
    });
    router.get("/created", |_ctx: HttpContext| async {
        HtmlResponse::with_status("<p>done</p>", StatusCode::CREATED)
    });
    HttpServer::new(router).test_client()
}

#[tokio::test]
async fn renders_html_with_content_type() {
    let res = client().get("/hello/Alice").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text(), "<h1>Hello Alice</h1>");
    assert_eq!(res.header("content-type"), Some("text/html; charset=utf-8"));
}

#[tokio::test]
async fn user_input_is_html_escaped() {
    let res = client()
        .get("/hello/%3Cscript%3Ealert(1)%3C%2Fscript%3E")
        .send()
        .await;
    let html = res.text();
    assert!(!html.contains("<script>"), "{html}");
    assert!(html.contains("&lt;script&gt;"), "{html}");
}

#[tokio::test]
async fn template_errors_are_500_without_detail() {
    let res = client().get("/broken").send().await;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!res.text().contains("missing_variable"), "{}", res.text());
}

#[tokio::test]
async fn html_response_keeps_its_status() {
    let res = client().get("/created").send().await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(res.text(), "<p>done</p>");
}
