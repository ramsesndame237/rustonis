# ADR-004 : Moteur HTTP maison sur hyper + tokio

**Statut :** Proposé
**Date :** 2026-12-06
**Remplace :** ADR-001 (Axum comme HTTP Engine)

---

## Contexte

L'ADR-001 a fait de Rustonis une surcouche d'Axum. En pratique :

- Le routage, les extracteurs, les réponses et les middlewares sont ceux d'Axum. Rustonis
  n'apporte qu'une façade fine (`Router`, `HttpServer`) et quelques types de réponse.
- L'isolation prévue dans `rustonis-http` n'a pas tenu : `rustonis-auth`, `rustonis-validator`,
  `rustonis-views` et `rustonis-ws` dépendent directement d'Axum (`FromRequest`,
  `FromRequestParts`, `IntoResponse`, `WebSocketUpgrade`).
- Le modèle de handler est celui d'Axum (extracteurs typés en paramètres), pas celui
  d'AdonisJS (un `HttpContext` unique).

Cela contredit la vision du projet : **un framework pensé de zéro**, dont le cœur HTTP
porte l'identité, comme l'ADR-003 l'a déjà décidé pour le container IoC.

## Décision

Rustonis implémente sa propre couche HTTP — routeur, contexte de requête, réponses,
middlewares, serveur — directement au-dessus de **hyper 1.x** et **tokio**.
Axum, Tower et tower-http sont retirés du workspace.

### Ce que l'on écrit, ce que l'on garde

```
Code applicatif
  └─ Rustonis           ← ÉCRIT PAR NOUS : HttpContext, Router, Middleware, Server, réponses, erreurs
      ├─ http           ← gardé : types partagés (Method, StatusCode, HeaderMap, Uri), aucune logique
      ├─ hyper          ← gardé : protocole HTTP/1.1 et HTTP/2 (parsing, keep-alive, upgrade)
      └─ tokio          ← gardé : runtime async, sockets
```

| Brique | Décision | Raison |
|---|---|---|
| Axum, Tower, tower-http | **Retirés** | C'est la couche « framework » : elle doit être la nôtre. |
| hyper (+ hyper-util, http-body-util) | **Gardé** | Un parser HTTP est un sujet de sécurité (request smuggling, en-têtes malformés, HTTP/2). L'écrire nous-mêmes n'apporte rien à l'utilisateur et ajoute du risque. |
| `http` | **Gardé** | Simple vocabulaire de types, standard de fait de l'écosystème. |
| tokio | **Gardé** | Runtime async de référence. |

C'est le même partage qu'AdonisJS : il s'appuie sur le module `http` de Node et écrit
lui-même tout le reste.

---

## Conception

### 1. `HttpContext` — un seul paramètre par handler

Comme dans AdonisJS, chaque handler reçoit **un** contexte qui donne accès à tout.
Pas d'extracteurs typés en paramètres.

```rust
use rustonis_http::prelude::*;

pub struct UsersController;

impl UsersController {
    pub async fn show(ctx: HttpContext) -> Result<JsonResponse<User>, AppError> {
        let id: i64 = ctx.param("id")?;                  // 400 si absent ou mal typé
        let users = ctx.make::<UserService>().await?;    // résolution via le container IoC
        let user = users.find(id).await?
            .ok_or_else(|| AppError::not_found("User not found"))?;
        Ok(JsonResponse::ok(user))
    }

    pub async fn store(mut ctx: HttpContext) -> Result<JsonResponse<User>, AppError> {
        let input = ctx.validate::<CreateUser>().await?; // 400 JSON invalide, 422 règles
        let author = ctx.auth().user()?;                 // 401 si non authentifié
        // ...
    }
}
```

API du contexte (première version) :

| Accès | Rôle |
|---|---|
| `ctx.request()` | méthode, URI, en-têtes, `ip()` (adresse réelle du pair, voir §5) |
| `ctx.param::<T>(name)` | paramètre de route typé |
| `ctx.query::<T>()` | query string désérialisée |
| `ctx.json::<T>().await` / `ctx.body_bytes().await` | corps de requête (limite de taille appliquée) |
| `ctx.make::<T>().await` | service résolu depuis le container de `rustonis-core` |
| `ctx.extensions()` | stockage typé, utilisé par les middlewares et les autres crates |

**Extensibilité sans couplage :** les autres crates ajoutent leurs capacités par des
*extension traits*, et `rustonis-http` ne dépend d'aucune d'elles :

- `rustonis-validator` → `ValidateExt` : `ctx.validate::<T>()`
- `rustonis-auth` → `AuthExt` : `ctx.auth()`, alimenté par le middleware d'auth
- `rustonis-views` → `ViewExt` : `ctx.view("users/show", &data)`

**Pourquoi un contexte possédé (`HttpContext`) et pas `&mut HttpContext` :** une
`async fn` qui emprunte son argument produit un futur lié à une durée de vie, ce qui
impose des bornes HRTB complexes pour stocker le handler. Un contexte déplacé dans le
handler garde la signature simple et les messages d'erreur du compilateur lisibles.

### 2. Handlers et réponses

Un handler est n'importe quelle fonction `async fn(HttpContext) -> R` où `R: IntoResponse`.
Pas de macro nécessaire.

```rust
pub trait IntoResponse {
    fn into_response(self) -> Response;
}
```

Implémenté par : `Response`, `&'static str`, `String`, `StatusCode`, `JsonResponse<T>`,
`NoContent`, `AppError`, `Result<T: IntoResponse, E: IntoResponse>`, et par
`HtmlResponse` dans `rustonis-views`.

`AppError` conserve son format JSON actuel (`{ "error", "message", "errors"? }`).
Un panic dans un handler est intercepté et converti en 500, sans couper la connexion.

### 3. Routeur

Arbre de segments écrit par nous :

- Priorité : segment statique > paramètre `{id}` > joker `{*rest}`.
- Les conflits (deux routes identiques, paramètres concurrents au même niveau) sont
  détectés **au démarrage** avec un message clair, pas à la première requête.
- 404 si aucun chemin ne correspond ; 405 avec en-tête `Allow` si le chemin existe
  mais pas la méthode. `HEAD` est servi automatiquement par la route `GET`.

```rust
// start/routes.rs
pub fn register(router: &mut Router) {
    router.get("/", HomeController::index);

    router.group("/api/v1", |r| {
        r.get("/users", UsersController::index);
        r.get("/users/{id}", UsersController::show);
        r.post("/users", UsersController::store).middleware(auth("api"));
    })
    .middleware(throttle(100, Duration::from_secs(60)));
}
```

Plus tard : routes nommées (`.as_name("users.show")`) et génération d'URL.

### 4. Middlewares

Un middleware reçoit le contexte et la suite de la chaîne :

```rust
pub async fn log_requests(ctx: HttpContext, next: Next) -> Response {
    let started = Instant::now();
    let (method, path) = (ctx.request().method().clone(), ctx.request().uri().path().to_owned());
    let response = next.run(ctx).await;
    tracing::info!(%method, %path, status = %response.status(), elapsed = ?started.elapsed());
    response
}
```

Trois niveaux, comme AdonisJS : **globaux** (`start/kernel.rs`), **de groupe** et
**de route**. Middlewares fournis : journalisation des requêtes, CORS, rate limiting,
limite de taille du corps, timeout.

Pas de compatibilité Tower dans l'API publique. Un adaptateur optionnel pourra être
ajouté plus tard si le besoin apparaît.

### 5. Serveur

- `hyper-util` en mode auto : HTTP/1.1 et HTTP/2 sur la même socket.
- **Arrêt propre** : sur Ctrl-C / SIGTERM, on cesse d'accepter, on laisse finir les
  requêtes en cours (délai configurable).
- **Adresse IP réelle** : `ctx.request().ip()` vient de la socket. `X-Forwarded-For`
  n'est pris en compte que derrière des proxys déclarés de confiance (`trusted_proxies`).
  Cela corrige le rate limiter actuel, qui fait confiance à un en-tête que n'importe quel
  client peut forger et qui, sans cet en-tête, met tous les clients dans le même compteur.
- **Limites par défaut** : taille du corps (1 Mio), délai de lecture des en-têtes
  (protection slowloris), keep-alive.

### 6. Tests

Un `TestClient` exécute le routeur en mémoire, sans socket :

```rust
let client = TestClient::new(app);
let res = client.get("/users/1").send().await;
assert_eq!(res.status(), 200);
let user: User = res.json();
```

Il remplace les `oneshot` d'Axum dans les tests existants et pose la base de
`rustonis-testing` (TEST-001).

### 7. WebSockets

L'upgrade HTTP est géré par hyper et notre routeur. Pour le **protocole de trames**
WebSocket (RFC 6455 : masquage, fragmentation, validation UTF-8, fermeture), on utilise
`tokio-tungstenite`, pour la même raison que hyper : c'est du parsing de protocole
sensible. L'API publique (`WsHandler`, `WsHub`, `WsContext`) reste celle de `rustonis-ws`.

### 8. Emprunts à NestJS

NestJS a la meilleure *structure du cycle de requête* de l'écosystème Node : chaque
étape a un rôle unique (middleware, guard, interceptor, pipe, handler, exception filter).
On en reprend l'esprit, adapté à Rust (pas de réflexion à l'exécution, pas de décorateurs
TypeScript).

**Pipeline d'une requête Rustonis :**

```
Middlewares globaux ─► routage ─► middlewares de groupe/route ─► Guards ─► Handler
        │                                                                     │
        └──────────────── toute erreur ─► ExceptionHandler ─► Response ◄──────┘
```

| Concept NestJS | Décision | Équivalent Rustonis |
|---|---|---|
| **Guards** (`CanActivate`) | ✅ Adopté | Trait `Guard` : `async fn check(&self, ctx: &HttpContext) -> Result<(), AppError>`. Autorise ou refuse, ne touche pas à la réponse. Plus lisible qu'un middleware pour l'autorisation. |
| **Métadonnées de route** (`SetMetadata` + `Reflector`) | ✅ Adopté | `.meta(Roles(["admin"]))` sur une route ou un groupe, lu par `ctx.route().meta::<Roles>()`. Typé, sans chaîne magique. |
| **Exception filters** | ✅ Adopté | Un `ExceptionHandler` global (comme `app/exceptions/handler` d'AdonisJS) : convertit toute erreur en réponse, journalise les 5xx. Personnalisable dans `start/kernel.rs`. |
| **Codes d'erreur lisibles par machine** | ✅ Adopté | `AppError` porte un `code` stable (`E_ROUTE_NOT_FOUND`, `E_VALIDATION_FAILURE`…), convention déjà utilisée par AdonisJS. |
| **Détection des routes dupliquées / masquées** | ✅ Déjà prévu | Conflits détectés au démarrage (§3). |
| **Pipes** (validation / transformation) | ✅ Sous forme explicite | `ctx.validate::<T>()` et `ctx.param::<T>()` : la transformation est un appel visible, pas une annotation. |
| **Interceptors** | ❌ Fusionné | Un middleware entoure déjà le handler (avant / après) ; un second concept ajouterait de la complexité sans capacité nouvelle. |
| **Controllers à décorateurs** (`@Controller`, `@Get`) | 🕒 Plus tard | Macros `#[controller("/users")]` + `#[get("/{id}")]`, montées par `router.controller::<UsersController>()`. `start/routes.rs` reste la voie principale (HTTP-010). |
| **Providers à portée requête** (`Scope.REQUEST`) | 🕒 Plus tard | `container.bind_scoped::<T>()`, une instance par `HttpContext` (IOC-008). |
| **Hooks de cycle de vie** (`onModuleDestroy`, `beforeApplicationShutdown`) | 🕒 Plus tard | `ServiceProvider::shutdown()` appelé pendant l'arrêt propre (IOC-009). |
| **Override de providers en test** (`Test.createTestingModule`) | 🕒 Plus tard | `TestClient` avec container surchargeable (TEST-001). |
| **OpenAPI généré** (`@nestjs/swagger`) | 🕒 Plus tard | Spécification générée depuis les routes et les types validés (OPENAPI-001), base du générateur de client TypeScript (CLIENT-001). |
| **Observabilité branchée sur le cycle de vie** (`@nestjs/observe`, v12) | 🕒 Plus tard | Spans nommés par route et contrôleur, le routeur connaissant le motif de la route (OBS-001). |
| **`nest g resource`** | 🕒 Plus tard | `rustonis make resource <Name>` : contrôleur, service, validator, model, test. |
| **Modules** (`@Module` imports / exports) | ❌ Rejeté | Les `ServiceProvider` d'AdonisJS et la visibilité des modules Rust couvrent le besoin, sans une seconde hiérarchie à apprendre. |
| **DI par réflexion** (`@Injectable`, types à l'exécution) | ❌ Impossible en Rust | Résolution explicite `ctx.make::<T>()`, puis macro `#[inject]` à la compilation (IOC-006). |

---

## Conséquences

**Positives**
- Le cœur HTTP est celui de Rustonis : API à la AdonisJS, messages d'erreur maîtrisés.
- Plus aucun couplage des crates à un framework tiers ; elles dépendent de `rustonis-http`.
- Moins de dépendances (Axum, Tower, tower-http, matchit…).

**Négatives**
- Plus de code à écrire et à maintenir : routeur, middlewares, serveur.
- Perte de l'écosystème de middlewares Tower prêts à l'emploi.
- Changement cassant de toute l'API HTTP (acceptable : rien n'est publié, aucun utilisateur).

**Risques et parades**
- *Bugs de routage* → tests exhaustifs du routeur (priorités, conflits, 404/405).
- *Performance* → benchmark comparatif avec Axum avant la v1 (BENCH-001).
- *Sécurité* → le protocole reste chez hyper ; limites par défaut prudentes.

---

## Plan de migration

Chaque étape est une PR vers `develop` et laisse le workspace compilable : aucune crate
ne dépend aujourd'hui de `rustonis-http`, on peut donc les migrer une par une.

| # | PR | Contenu |
|---|---|---|
| 1 | Cet ADR | Validation de la conception |
| 2 | `rustonis-http` : cœur | `HttpContext`, `IntoResponse`, `Handler`, routeur, chaîne de middlewares, serveur hyper, `AppError` / `JsonResponse` / `NoContent`, rate limiter corrigé, `TestClient`. Axum et Tower retirés de cette crate. |
| 3 | `rustonis-http` : pipeline | Guards, métadonnées de route, `ExceptionHandler`, codes d'erreur ; middlewares fournis : log, CORS, limite de corps, timeout |
| 4 | validator, auth, views | `ValidateExt`, `AuthExt` + middleware `auth("api")` (livre AUTH-005), `HtmlResponse` |
| 5 | `rustonis-ws` | Upgrade via hyper + `tokio-tungstenite` |
| 6 | CLI | Templates `rustonis new` et `make controller` au format `HttpContext`, projet généré dépendant de Rustonis (CLI-004) |
| 7 | Nettoyage | Axum et Tower absents de `Cargo.lock` ; vérification en CI (`cargo tree -i axum` doit échouer) |
