# Rustonis — Roadmap & Organisation des Tâches

> Dernière mise à jour : 2026-12-06
> État : 12 crates en place (alpha). Prochain objectif : brancher le projet généré sur le framework.

Légende : `[x]` fait · `[ ]` à faire · 🟡 partiel (ce qui manque est précisé)

---

## Phases de Développement

```
v0.1-0.3  Foundation       ✅ Complété (sauf macros d'injection)
v0.4      Validation        ✅ Complété
v0.5-0.6  Core Features    🟡 Base livrée, fonctionnalités avancées à faire  ← On est ici
v0.7-1.0  Advanced         🟡 Queue / WS / Cache livrés en version minimale
v1.x      Ecosystem
```

> **Note sur la numérotation.** Les messages de commit historiques utilisent leur propre
> numérotation (ORM « v0.5 », Auth « v0.6 », Cache « v0.7 », Mailer + Views « v0.8 »,
> Queue « v0.9 », WS « v0.10 »). Toutes les crates sont encore en `0.1.0`.
> La numérotation de référence est celle des milestones ci-dessous.

---

## Phase 1 — Foundation (v0.1 → v0.3)

**Objectif :** Un développeur peut créer un projet avec `rustonis new`, démarrer
un serveur, définir des routes, injecter des dépendances.

**Critère de succès :** "Hello World" avec IoC Container fonctionnel en 5 minutes.

### Milestone v0.1 — Squelette & CLI

- [x] **CLI-001** — `rustonis new <name>` génère la structure AdonisJS-like complète
- [x] **CLI-002** — `rustonis serve` démarre le serveur de dev
- [x] **CLI-003** — `rustonis serve --watch` avec hot reload (cargo-watch)
- [ ] **CLI-004** — Le projet généré dépend réellement des crates Rustonis
  (aujourd'hui : projet Axum simple, `use rustonis::prelude::*` en commentaire)
- [ ] **CLI-005** — Crate parapluie `rustonis` avec `prelude` et features
  (`orm`, `auth`, `mailer`…) pour une seule dépendance côté utilisateur
- [x] **CORE-001** — `rustonis-core` transformé de binaire en lib crate
- [x] **CORE-002** — Structure de workspace propre (cli / core / macros)
- [x] **CORE-003** — Système de configuration typé (`.env` → structs Rust)

### Milestone v0.2 — IoC Container

> Composant le plus critique et différenciant du framework.

- [x] **IOC-001** — `Container` struct avec `bind_singleton<T>` et `bind_transient<T>`
- [x] **IOC-002** — `container.make::<T>()` pour résoudre une dépendance
- [x] **IOC-003** — `Application` struct qui orchestre les providers
- [x] **IOC-004** — Trait `ServiceProvider` avec `register()` et `boot()`
- [ ] **IOC-005** — Macro proc `#[provider]` — code generation du boilerplate (placeholder no-op)
- [ ] **IOC-006** — Macro proc `#[inject]` — injection automatique dans les structs (placeholder no-op)
- [x] **IOC-007** — Tests unitaires du container (singleton, transient, résolution cyclique)

### Milestone v0.3 — HTTP & Routing ✅

- [x] **HTTP-001** — Intégration Axum comme HTTP engine (isolation via `rustonis-http`)
- [x] **HTTP-002** — `Router` avec méthodes `get`, `post`, `put`, `patch`, `delete`
- [x] **HTTP-003** — Route groups avec `group(prefix, callback)` et `merge()`
- [x] **HTTP-004** — `start/routes.rs` — point d'entrée des routes comme dans Adonis
- [x] **HTTP-005** — `start/kernel.rs` — registration des middleware globaux via `HttpServer::layer()`
- [x] **HTTP-006** — Placeholder `#[controller]` — macro proc à compléter en v0.4+
- [x] **HTTP-007** — `JsonResponse<T>` et `NoContent` — types HTTP typés
- [x] **HTTP-008** — Gestion d'erreurs HTTP unifiée (`AppError` → HTTP response)
- [x] **HTTP-009** — `rustonis make controller <Name> [--resource]` — générateur CLI
- [ ] **HTTP-010** — Macro `#[controller]` réelle (aujourd'hui placeholder no-op)

---

## Phase 2 — Core Features (v0.4 → v0.6)

**Objectif :** Une vraie app CRUD avec auth, base de données et emails est possible.

### Milestone v0.4 — Validation ✅

- [x] **VAL-001** — `rustonis-validator` — crate de validation
- [x] **VAL-002** — `#[derive(Validate)]` avec attributs de champ (style VineJS)
- [x] **VAL-003** — Type `Valid<T>` — extracteur Axum qui valide automatiquement
- [x] **VAL-004** — Règles built-in : required, email, url, alphanumeric, min_length, max_length, min, max, confirmed, one_of
- [x] **VAL-005** — Messages d'erreur customisables via `message = "..."`
- [x] **VAL-006** — `rustonis make validator <Name>` — générateur CLI

### Milestone v0.5 — ORM 🟡

- [x] **ORM-001** — `rustonis-orm` — crate ORM basée sur SQLx (`AnyPool`)
- [x] **ORM-002** — Macro `#[derive(model)]` + `#[model(table = "...")]` — génère le boilerplate Active Record (`find`, `all`, `count`, `exists`, `insert`…)
- [x] **ORM-003** — Query builder fluent : `where_eq/gt/lt/null…`, `order_by`, `limit`, `offset`, `paginate`, `first`, `count`, `delete`
- [ ] **ORM-004** — Relations : `#[has_many]`, `#[belongs_to]`, `#[has_one]`
- [ ] **ORM-005** — Preloading / eager loading des relations
- [x] **ORM-006** — Support multi-DB : PostgreSQL, MySQL, SQLite (features Cargo)
- [x] **ORM-007** — Système de migrations SQL (`rustonis db migrate`, `rollback`, `fresh`)
- [x] **ORM-008** — Seeds SQL (`rustonis db seed`, fichiers `database/seeders/*.sql`)
- [x] **ORM-009** — `rustonis make model <Name> [--migration]` — générateur CLI
- [ ] **ORM-010** — Futures `Send` dans le trait `Model` (aujourd'hui `async fn` dans un trait public, cf. `#[allow(async_fn_in_trait)]`)

### Milestone v0.6 — Auth, Mailer, Views 🟡

- [x] **AUTH-001** — `rustonis-auth` — base JWT (`JwtConfig`, `Claims`)
- [ ] **AUTH-002** — `SessionGuard` — auth par session
- [ ] **AUTH-003** — `BearerTokenGuard` — auth par token opaque
- [x] **AUTH-004** — `JwtGuard` — extracteur Axum avec vérification de rôle (`has_role`, `require_role`)
- [ ] **AUTH-005** — `AuthMiddleware::guard("api")` — middleware de protection des groupes de routes
- 🟡 **AUTH-006** — Hash des mots de passe : trait `PasswordHasher` + `BcryptHasher` livrés ; argon2 (prévu initialement) à ajouter
- [x] **MAIL-001** — `rustonis-mailer` — système d'envoi d'emails (`MailMessage`, `MailTransport`)
- [ ] **MAIL-002** — Trait `Mailable` pour définir un mail
- [ ] **MAIL-003** — Templates d'email (Tera, via `rustonis-views`)
- 🟡 **MAIL-004** — Drivers : SMTP livré (`SmtpMailer`) ; SES et Mailgun à faire
- [x] **MAIL-005** — `rustonis make mailer <Name>` — générateur CLI
- [x] **VIEW-001** — `rustonis-views` — moteur de templates Tera (`ViewEngine`, façade `View`, `HtmlResponse`)
- [x] **VIEW-002** — `rustonis make view <name>` — générateur CLI

---

## Phase 3 — Advanced Features (v0.7 → v1.0)

**Objectif :** Fonctionnalités avancées pour applications de production.

### Milestone v0.7 — Queues & WebSockets 🟡

- [x] **QUEUE-001** — `rustonis-queue` — `Job`, `Dispatcher`, `Worker` (concurrence configurable)
- 🟡 **QUEUE-002** — Drivers : `InMemoryQueue` livré ; Redis et DB (SQLite/Postgres) à faire
- [x] **QUEUE-003** — `rustonis make job <Name>` — générateur CLI
- [x] **WS-001** — `rustonis-ws` — `WsHandler`, `WsHub` avec rooms et broadcast
- [ ] **WS-002** — Auth middleware pour les channels WS
- [x] **WS-003** — `rustonis make ws <Name>` — générateur CLI

### Milestone v0.8 — Cache & Rate Limiting 🟡

- 🟡 **CACHE-001** — `rustonis-cache` — façade `Cache` + trait `CacheStore` + `InMemoryStore` livrés ; driver Redis à faire
- [x] **RATE-001** — Rate limiting intégré (`RateLimitLayer` dans `rustonis-http`)

### Milestone v0.9 — Observabilité & Hot Reload

- [ ] **OBS-001** — OpenTelemetry intégré au boot (traces, metrics, logs)
- [ ] **OBS-002** — Dashboard dev `/rustonis-devtools` en mode développement
- [ ] **HOT-001** — Hot reload amélioré (vrai HMR, pas juste restart)
- [ ] **SSE-001** — `rustonis-sse` — Server-Sent Events (équivalent Transmit)

### Milestone v1.0 — Stabilisation

- [ ] **DOC-001** — Documentation complète (guides + API reference)
- [ ] **TEST-001** — `rustonis-testing` — helpers de test (équivalent Japa)
- [ ] **BENCH-001** — Benchmarks publics vs Axum bare metal, vs Loco
- [ ] **DEMO-001** — Application de démonstration officielle (blog ou SaaS simple)
- [ ] **REL-001** — Choix d'une licence (MIT / Apache-2.0) et publication sur crates.io

---

## Phase 4 — Ecosystem (v1.x)

- [ ] **BUS-001** — `rustonis-bus` — Message Bus (Kafka, RabbitMQ, NATS)
- [ ] **BUS-002** — `rustonis make:listener <Name>` pour les consumers
- [ ] **ADMIN-001** — Admin Panel Generator (`rustonis make:admin <Model>`)
- [ ] **CLIENT-001** — API Client TypeScript Generator (`rustonis generate:client`)
- [ ] **DEPLOY-001** — `rustonis deploy:docker` — Dockerfile optimisé
- [ ] **DEPLOY-002** — `rustonis deploy:fly` — Deploy Fly.io
- [ ] **DEPLOY-003** — `rustonis deploy:railway` — Deploy Railway
- [ ] **REPL-001** — `rustonis repl` — REPL avec contexte app chargé
- [ ] **STUDIO-001** — `rustonis db:studio` — GUI web pour la DB

---

## Outillage projet

- [x] **INFRA-001** — Branche `develop` + workflow PR vers `develop`
- [ ] **INFRA-004** — Règles de protection GitHub sur `develop` / `master` (PR + checks CI obligatoires)
- [x] **INFRA-002** — CI GitHub Actions : `fmt --check`, `clippy -D warnings`, `cargo test`
- [x] **INFRA-003** — README (présentation, crates, démarrage, contribution)

---

## Prochaines Actions

Par ordre de priorité :

1. **CLI-004 / CLI-005** — Faire dépendre le projet généré par `rustonis new` des crates Rustonis,
   idéalement via une crate parapluie `rustonis`. Sans ça, le framework n'est pas
   utilisable de bout en bout.
2. **IOC-005 / IOC-006** — Rendre `#[provider]` et `#[inject]` fonctionnelles : c'est le
   différenciateur annoncé du framework.
3. **AUTH-005** — Middleware de protection des groupes de routes.
4. **ORM-004 / ORM-005** — Relations et eager loading.
5. **TEST-001** — `rustonis-testing`, pour tester une app Rustonis sans boilerplate.

---

## Organisation des Issues GitHub (Labels suggérés)

```
area/cli          → Tout ce qui touche rustonis-cli
area/core         → rustonis-core, IoC Container
area/orm          → rustonis-orm
area/auth         → rustonis-auth
area/validator    → rustonis-validator
area/mailer       → rustonis-mailer
area/queue        → rustonis-queue
area/ws           → rustonis-ws
area/docs         → Documentation

type/feature      → Nouvelle feature
type/bug          → Bug fix
type/refactor     → Refactoring
type/test         → Tests

priority/p0       → Bloquant
priority/p1       → Important
priority/p2       → Nice to have

good-first-issue  → Pour les nouveaux contributeurs
```
