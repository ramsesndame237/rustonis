//! In-memory test client: runs requests through the full pipeline without a socket.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use bytes::Bytes;
use http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use http_body_util::BodyExt;
use serde::{de::DeserializeOwned, Serialize};

use crate::{app::App, body::RequestBody};

/// ```rust,ignore
/// let client = HttpServer::new(router).test_client();
/// let res = client.get("/users/1").send().await;
/// assert_eq!(res.status(), 200);
/// let user: User = res.json();
/// ```
#[derive(Clone)]
pub struct TestClient {
    app: Arc<App>,
}

impl TestClient {
    pub(crate) fn new(app: Arc<App>) -> Self {
        Self { app }
    }

    pub fn get(&self, path: &str) -> TestRequest {
        self.request(Method::GET, path)
    }

    pub fn post(&self, path: &str) -> TestRequest {
        self.request(Method::POST, path)
    }

    pub fn put(&self, path: &str) -> TestRequest {
        self.request(Method::PUT, path)
    }

    pub fn patch(&self, path: &str) -> TestRequest {
        self.request(Method::PATCH, path)
    }

    pub fn delete(&self, path: &str) -> TestRequest {
        self.request(Method::DELETE, path)
    }

    pub fn request(&self, method: Method, path: &str) -> TestRequest {
        TestRequest {
            app: Arc::clone(&self.app),
            method,
            uri: path.to_owned(),
            headers: HeaderMap::new(),
            body: Bytes::new(),
            peer: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50000),
        }
    }
}

/// A request being built by [`TestClient`].
pub struct TestRequest {
    app: Arc<App>,
    method: Method,
    uri: String,
    headers: HeaderMap,
    body: Bytes,
    peer: SocketAddr,
}

impl TestRequest {
    /// # Panics
    /// On an invalid header name or value.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.append(
            HeaderName::try_from(name).expect("invalid header name"),
            HeaderValue::try_from(value).expect("invalid header value"),
        );
        self
    }

    /// JSON body, with `Content-Type: application/json`.
    pub fn json<T: Serialize + ?Sized>(mut self, body: &T) -> Self {
        self.body = serde_json::to_vec(body)
            .expect("serializable test body")
            .into();
        self.headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        self
    }

    /// Raw body.
    pub fn body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self
    }

    /// IP of the simulated socket peer (default `127.0.0.1`).
    pub fn peer_ip(mut self, ip: IpAddr) -> Self {
        self.peer = SocketAddr::new(ip, self.peer.port());
        self
    }

    pub async fn send(self) -> TestResponse {
        let mut builder = http::Request::builder().method(self.method).uri(self.uri);
        if let Some(headers) = builder.headers_mut() {
            *headers = self.headers;
        }
        let request = builder
            .body(RequestBody::Bytes(self.body))
            .expect("valid test request");

        let response = self.app.handle(request, Some(self.peer)).await;
        let (parts, body) = response.into_parts();
        let body = match body.collect().await {
            Ok(collected) => collected.to_bytes(),
            Err(never) => match never {},
        };

        TestResponse {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }
}

/// Response captured by [`TestClient`].
#[derive(Debug)]
pub struct TestResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl TestResponse {
    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    pub fn bytes(&self) -> &Bytes {
        &self.body
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// # Panics
    /// If the body is not valid JSON for `T`.
    pub fn json<T: DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|err| panic!("response is not valid JSON ({err}): {}", self.text()))
    }
}
