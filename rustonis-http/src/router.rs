use std::sync::Arc;

use http::Method;

use http::Extensions;

use crate::{
    guard::{Guard, SharedGuard},
    handler::{Handler, SharedHandler},
    middleware::{Middleware, SharedMiddleware},
};

/// Route declarations, usually written in `start/routes.rs`.
///
/// ```rust,ignore
/// pub fn register(router: &mut Router) {
///     router.get("/", HomeController::index);
///
/// pub fn register() -> Router {
///     Router::new()
///         .get("/", HomeController::index)
///         .group("/api/v1", |r| {
///             r.get("/users", UsersController::index)
///              .post("/users", UsersController::create)
///              .get("/users/{id}", UsersController::show)
///              .put("/users/{id}", UsersController::update)
///              .delete("/users/{id}", UsersController::destroy)
///         })
/// }
/// ```
///
/// Route parameters are written `{name}`, a trailing wildcard `{*name}`.
/// Conflicts (duplicate routes, different parameter names at the same place)
/// are reported when the server is built, not at the first request.
#[derive(Default)]
pub struct Router {
    routes: Vec<RouteDef>,
}

pub(crate) struct RouteDef {
    pub(crate) method: Method,
    pub(crate) pattern: String,
    pub(crate) handler: SharedHandler,
    /// Middleware of the enclosing groups, outermost first.
    pub(crate) group_middleware: Vec<SharedMiddleware>,
    /// Middleware attached to this route only.
    pub(crate) middleware: Vec<SharedMiddleware>,
    /// Guards of the enclosing groups, outermost first.
    pub(crate) group_guards: Vec<SharedGuard>,
    /// Guards attached to this route only.
    pub(crate) guards: Vec<SharedGuard>,
    /// Typed metadata, read by guards and middleware through `ctx.route()`.
    pub(crate) meta: Extensions,
}

impl RouteDef {
    pub(crate) fn chain(&self) -> Vec<SharedMiddleware> {
        self.group_middleware
            .iter()
            .chain(self.middleware.iter())
            .cloned()
            .collect()
    }

    pub(crate) fn all_guards(&self) -> Vec<SharedGuard> {
        self.group_guards
            .iter()
            .chain(self.guards.iter())
            .cloned()
            .collect()
    }
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&mut self, path: &str, handler: impl Handler) -> RouteHandle<'_> {
        self.route(Method::GET, path, handler)
    }

    pub fn post(&mut self, path: &str, handler: impl Handler) -> RouteHandle<'_> {
        self.route(Method::POST, path, handler)
    }

    pub fn put(&mut self, path: &str, handler: impl Handler) -> RouteHandle<'_> {
        self.route(Method::PUT, path, handler)
    }

    pub fn patch(&mut self, path: &str, handler: impl Handler) -> RouteHandle<'_> {
        self.route(Method::PATCH, path, handler)
    }

    pub fn delete(&mut self, path: &str, handler: impl Handler) -> RouteHandle<'_> {
        self.route(Method::DELETE, path, handler)
    }

    /// Route for any method, e.g. `Method::OPTIONS`.
    pub fn route(&mut self, method: Method, path: &str, handler: impl Handler) -> RouteHandle<'_> {
        self.routes.push(RouteDef {
            method,
            pattern: normalize(path),
            handler: Arc::new(handler),
            group_middleware: Vec::new(),
            middleware: Vec::new(),
            group_guards: Vec::new(),
            guards: Vec::new(),
            meta: Extensions::new(),
        });
        RouteHandle {
            route: self.routes.last_mut().expect("route just pushed"),
        }
    }

    /// Routes sharing a path prefix (and, through the returned handle, middleware).
    pub fn group(&mut self, prefix: &str, define: impl FnOnce(&mut Router)) -> GroupHandle<'_> {
        let mut group = Router::new();
        define(&mut group);

        let start = self.routes.len();
        for mut route in group.routes {
            route.pattern = join(prefix, &route.pattern);
            self.routes.push(route);
        }
        GroupHandle {
            routes: &mut self.routes[start..],
            middleware_position: 0,
            guard_position: 0,
        }
    }

    /// Adds all the routes of another router (e.g. one per feature).
    pub fn merge(&mut self, other: Router) {
        self.routes.extend(other.routes);
    }

    pub(crate) fn into_routes(self) -> Vec<RouteDef> {
        self.routes
    }
}

/// Returned by `get`, `post`… to configure the route just declared.
pub struct RouteHandle<'a> {
    route: &'a mut RouteDef,
}

impl RouteHandle<'_> {
    /// Middleware run for this route only, after global and group middleware.
    pub fn middleware(self, middleware: impl Middleware) -> Self {
        self.route.middleware.push(Arc::new(middleware));
        self
    }

    /// Guard run for this route only, after the group guards.
    pub fn guard(self, guard: impl Guard) -> Self {
        self.route.guards.push(Arc::new(guard));
        self
    }

    /// Typed metadata for this route, e.g. `.meta(Roles(&["admin"]))`.
    /// Replaces a value of the same type set by an enclosing group.
    pub fn meta<T: Clone + Send + Sync + 'static>(self, value: T) -> Self {
        self.route.meta.insert(value);
        self
    }
}

/// Returned by `group` to configure every route of the group.
pub struct GroupHandle<'a> {
    routes: &'a mut [RouteDef],
    middleware_position: usize,
    guard_position: usize,
}

impl GroupHandle<'_> {
    /// Middleware run for every route of the group, before nested groups'
    /// and routes' own middleware.
    pub fn middleware(mut self, middleware: impl Middleware) -> Self {
        let middleware: SharedMiddleware = Arc::new(middleware);
        for route in self.routes.iter_mut() {
            route
                .group_middleware
                .insert(self.middleware_position, Arc::clone(&middleware));
        }
        self.middleware_position += 1;
        self
    }

    /// Guard run for every route of the group, before nested groups' and
    /// routes' own guards.
    pub fn guard(mut self, guard: impl Guard) -> Self {
        let guard: SharedGuard = Arc::new(guard);
        for route in self.routes.iter_mut() {
            route
                .group_guards
                .insert(self.guard_position, Arc::clone(&guard));
        }
        self.guard_position += 1;
        self
    }

    /// Typed metadata for every route of the group. A value of the same type
    /// set on a route or a nested group takes precedence.
    pub fn meta<T: Clone + Send + Sync + 'static>(self, value: T) -> Self {
        for route in self.routes.iter_mut() {
            if route.meta.get::<T>().is_none() {
                route.meta.insert(value.clone());
            }
        }
        self
    }
}

fn normalize(path: &str) -> String {
    let joined = path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    format!("/{joined}")
}

fn join(prefix: &str, path: &str) -> String {
    normalize(&format!("{prefix}/{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalized_and_prefixed() {
        assert_eq!(normalize(""), "/");
        assert_eq!(normalize("users/"), "/users");
        assert_eq!(join("/api/v1/", "/"), "/api/v1");
        assert_eq!(join("/api", "/users/{id}"), "/api/users/{id}");
    }
}
