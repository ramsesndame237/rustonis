# Rustonis

**The AdonisJS of Rust. Familiar architecture, zero compromises.**

Rustonis is a batteries-included web framework for Rust, built on top of [Axum](https://github.com/tokio-rs/axum).
It brings the conventions of AdonisJS (service providers, `start/routes.rs`, `start/kernel.rs`,
an Ace-like CLI, Lucid-style models, VineJS-style validation) to developers moving from
JavaScript/TypeScript to Rust.

[![CI](https://github.com/ramsesndame237/rustonis/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/ramsesndame237/rustonis/actions/workflows/ci.yml)

> **Status: early alpha.** APIs change without notice, nothing is published on crates.io yet,
> and some pieces are still placeholders (see [Known limitations](#known-limitations)).
> Not ready for production.

---

## Crates

| Crate | What it does |
|---|---|
| `rustonis-core` | IoC `Container` (singleton / transient bindings), `ServiceProvider` lifecycle (`register` → `boot`), `Application`, typed config from `.env` |
| `rustonis-http` | `Router` façade over Axum (verbs, prefixed `group`, `merge`), `HttpServer` with global layers, `AppError` → HTTP response, `JsonResponse` / `NoContent`, `RateLimitLayer` |
| `rustonis-validator` | `#[derive(Validate)]` with field rules, `Valid<T>` Axum extractor (auto-422 on failure) |
| `rustonis-orm` | Active Record over SQLx (`AnyPool`): `#[derive(model)]`, fluent `QueryBuilder`, file-based migrations. Postgres / MySQL / SQLite via features |
| `rustonis-auth` | JWT (`JwtConfig`, `Claims`), `JwtGuard` extractor with role checks, bcrypt `PasswordHasher` |
| `rustonis-cache` | `Cache` façade (`get`, `put`, `remember`, `forget`…) over a pluggable `CacheStore`; `InMemoryStore` |
| `rustonis-mailer` | `MailMessage` builder, `MailTransport` trait, `SmtpMailer` (lettre) |
| `rustonis-views` | Tera-based `ViewEngine`, global `View` façade, `HtmlResponse` |
| `rustonis-queue` | `Job` trait, `Dispatcher`, `Worker` with configurable concurrency, `InMemoryQueue` |
| `rustonis-ws` | WebSockets: `WsHandler` trait, `WsHub` with rooms and broadcast |
| `rustonis-macros` | Proc-macros (`Validate`, `model`, and placeholders for `provider` / `inject` / `controller`) |
| `rustonis-cli` | The `rustonis` binary: project scaffolding, dev server, generators, database commands |

## Getting started

Requires a recent stable Rust toolchain.

### Install the CLI

```sh
cargo install --git https://github.com/ramsesndame237/rustonis rustonis-cli
```

### Create and run a project

```sh
rustonis new my-app
cd my-app
rustonis serve --watch   # hot reload, requires cargo-watch
```

`rustonis new` generates an AdonisJS-like layout:

```
src/
├── app/
│   ├── controllers/   models/   middleware/   validators/
│   └── services/      mailers/  jobs/
├── config/            # app.rs, database.rs
├── providers/
└── start/
    ├── routes.rs      # route definitions
    └── kernel.rs      # global middleware
```

### Use the crates in an existing project

Until the crates are published, depend on them through git:

```toml
[dependencies]
rustonis-http      = { git = "https://github.com/ramsesndame237/rustonis" }
rustonis-validator = { git = "https://github.com/ramsesndame237/rustonis" }
```

## A taste of the API

**Routing** (`start/routes.rs`)

```rust
use rustonis_http::Router;

pub fn register() -> Router {
    Router::new()
        .get("/", HomeController::index)
        .group("/api/v1", |r| {
            r.get("/users", UsersController::index)
             .post("/users", UsersController::create)
             .get("/users/{id}", UsersController::show)
        })
}
```

**Validation**

```rust
use rustonis_validator::{Valid, Validate};
use serde::Deserialize;

#[derive(Deserialize, Validate)]
struct CreateUser {
    #[validate(email)]
    email: String,
    #[validate(min_length = 8, message = "At least 8 characters")]
    password: String,
}

// Invalid input never reaches the handler: the extractor answers 422.
async fn create(Valid(input): Valid<CreateUser>) { /* ... */ }
```

**Models**

```rust
use rustonis_orm::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(model, Debug, Clone, Serialize, Deserialize)]
#[model(table = "users")]
pub struct User {
    pub id: i64,
    pub email: String,
}

let user   = User::find(1, db.pool()).await?;
let active = User::query()
    .where_eq("active", true)
    .order_by("created_at", "desc")
    .paginate(1, 20)
    .all(db.pool())
    .await?;
```

**Auth**

```rust
use rustonis_auth::JwtGuard;

async fn profile(guard: JwtGuard) -> String {
    format!("Hello, {}", guard.claims.sub)
}
```

Each crate's `lib.rs` documentation has a fuller quick start.

## CLI reference

| Command | Description |
|---|---|
| `rustonis new <name>` | Scaffold a new project |
| `rustonis serve [--watch] [--port <port>]` | Run the dev server (hot reload with `--watch`) |
| `rustonis make controller <Name> [--resource]` | Generate a controller |
| `rustonis make model <Name> [--migration]` | Generate a model (and a migration) |
| `rustonis make validator\|middleware\|mailer\|view\|job\|ws <Name>` | Other generators |
| `rustonis db migrate\|rollback\|fresh\|seed` | Run, revert, reset or seed the database |

Run `rustonis --help` or `rustonis <command> --help` for every option.

## Known limitations

- `rustonis new` scaffolds a plain Axum project: it does not depend on the Rustonis crates yet.
- `#[provider]`, `#[inject]` and `#[controller]` are no-op placeholders.
- ORM: no relations or eager loading yet.
- Auth: JWT only (no session or opaque-token guards); passwords use bcrypt.
- Cache and queue only ship in-memory drivers (no Redis or database driver).
- Mailer: SMTP only, no `Mailable` trait or templated emails.

The full plan lives in [docs/ROADMAP.md](docs/ROADMAP.md); the product vision in [docs/PRD.md](docs/PRD.md) (both in French).

## Contributing

- Branch from `develop` (`feature/…`, `fix/…`, `refactor/…`, `docs/…`) and open a pull request against `develop`.
  `develop` and `master` only receive merges through pull requests.
- Commits follow [Conventional Commits](https://www.conventionalcommits.org/): `feat(orm): …`, `fix(cli): …`.
- CI must pass. Run the same checks locally:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

No license has been chosen yet. Until one is added, all rights are reserved by the author.
