//! Segment tree used by the router.
//!
//! Priority when several routes could match: static segment > `{param}` > `{*wildcard}`.
//! The tree backtracks, so `/users/me` (static) and `/users/{id}` (param) coexist.

use std::sync::Arc;

use http::Method;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    Static(String),
    Param(Arc<str>),
    Wildcard(Arc<str>),
}

/// Parses a route pattern such as `/users/{id}/files/{*path}`.
pub(crate) fn parse_pattern(pattern: &str) -> Result<Vec<Segment>, String> {
    let raw: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let mut segments = Vec::with_capacity(raw.len());

    for (index, seg) in raw.iter().enumerate() {
        if let Some(inner) = seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            let (is_wildcard, name) = match inner.strip_prefix('*') {
                Some(name) => (true, name),
                None => (false, inner),
            };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!(
                    "invalid parameter name `{name}` in `{pattern}` (use letters, digits and `_`)"
                ));
            }
            if is_wildcard {
                if index != raw.len() - 1 {
                    return Err(format!(
                        "wildcard `{{*{name}}}` must be the last segment of `{pattern}`"
                    ));
                }
                segments.push(Segment::Wildcard(name.into()));
            } else {
                segments.push(Segment::Param(name.into()));
            }
        } else if seg.contains('{') || seg.contains('}') {
            return Err(format!(
                "segment `{seg}` in `{pattern}` mixes text and a parameter, which is not supported"
            ));
        } else if let Some(name) = seg.strip_prefix(':') {
            return Err(format!(
                "segment `{seg}` in `{pattern}` uses the `:param` syntax; write `{{{name}}}`"
            ));
        } else {
            segments.push(Segment::Static((*seg).to_owned()));
        }
    }
    Ok(segments)
}

type Endpoints = Vec<(Method, usize)>;

#[derive(Default)]
struct Node {
    statics: Vec<(String, Node)>,
    param: Option<(Arc<str>, Box<Node>)>,
    wildcard: Option<(Arc<str>, Endpoints)>,
    endpoints: Endpoints,
}

pub(crate) enum Lookup {
    Found {
        route: usize,
        params: Vec<(Arc<str>, String)>,
    },
    MethodNotAllowed {
        allowed: Vec<Method>,
    },
    NotFound,
}

#[derive(Default)]
pub(crate) struct RouteTree {
    root: Node,
}

impl RouteTree {
    /// Adds a route. Fails on a duplicate route or on conflicting parameter names.
    pub(crate) fn insert(
        &mut self,
        method: &Method,
        pattern: &str,
        route: usize,
    ) -> Result<(), String> {
        let segments = parse_pattern(pattern)?;
        let mut node = &mut self.root;

        for segment in &segments {
            match segment {
                Segment::Static(name) => {
                    let position = node.statics.iter().position(|(n, _)| n == name);
                    let position = match position {
                        Some(p) => p,
                        None => {
                            node.statics.push((name.clone(), Node::default()));
                            node.statics.len() - 1
                        }
                    };
                    node = &mut node.statics[position].1;
                }
                Segment::Param(name) => {
                    let (existing, child) = node
                        .param
                        .get_or_insert_with(|| (name.clone(), Box::default()));
                    if existing != name {
                        return Err(format!(
                            "`{pattern}` names a parameter `{{{name}}}` where another route already uses `{{{existing}}}`; use the same name"
                        ));
                    }
                    node = child;
                }
                Segment::Wildcard(name) => {
                    let (existing, endpoints) = node
                        .wildcard
                        .get_or_insert_with(|| (name.clone(), Vec::new()));
                    if existing != name {
                        return Err(format!(
                            "`{pattern}` names a wildcard `{{*{name}}}` where another route already uses `{{*{existing}}}`"
                        ));
                    }
                    return push_endpoint(endpoints, method, route, pattern);
                }
            }
        }
        push_endpoint(&mut node.endpoints, method, route, pattern)
    }

    pub(crate) fn lookup(&self, method: &Method, path: &str) -> Lookup {
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let mut params = Vec::new();
        let mut allowed = Vec::new();

        match find(&self.root, &segments, 0, method, &mut params, &mut allowed) {
            Some(route) => Lookup::Found { route, params },
            None if !allowed.is_empty() => {
                allowed.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                allowed.dedup();
                Lookup::MethodNotAllowed { allowed }
            }
            None => Lookup::NotFound,
        }
    }
}

fn push_endpoint(
    endpoints: &mut Endpoints,
    method: &Method,
    route: usize,
    pattern: &str,
) -> Result<(), String> {
    if endpoints.iter().any(|(m, _)| m == method) {
        return Err(format!("duplicate route {method} `{pattern}`"));
    }
    endpoints.push((method.clone(), route));
    Ok(())
}

/// Endpoint for `method`; `HEAD` falls back to `GET`.
fn pick(endpoints: &Endpoints, method: &Method, allowed: &mut Vec<Method>) -> Option<usize> {
    let exact = endpoints.iter().find(|(m, _)| m == method);
    let found = exact.or_else(|| {
        (method == Method::HEAD)
            .then(|| endpoints.iter().find(|(m, _)| m == Method::GET))
            .flatten()
    });
    match found {
        Some((_, route)) => Some(*route),
        None => {
            allowed.extend(endpoints.iter().map(|(m, _)| m.clone()));
            if endpoints.iter().any(|(m, _)| m == Method::GET) {
                allowed.push(Method::HEAD);
            }
            None
        }
    }
}

fn find(
    node: &Node,
    segments: &[&str],
    index: usize,
    method: &Method,
    params: &mut Vec<(Arc<str>, String)>,
    allowed: &mut Vec<Method>,
) -> Option<usize> {
    if index == segments.len() {
        return pick(&node.endpoints, method, allowed);
    }

    let segment = segments[index];

    if let Some((_, child)) = node.statics.iter().find(|(name, _)| name == segment) {
        if let Some(route) = find(child, segments, index + 1, method, params, allowed) {
            return Some(route);
        }
    }

    if let Some((name, child)) = &node.param {
        params.push((name.clone(), percent_decode(segment)));
        if let Some(route) = find(child, segments, index + 1, method, params, allowed) {
            return Some(route);
        }
        params.pop();
    }

    if let Some((name, endpoints)) = &node.wildcard {
        if let Some(route) = pick(endpoints, method, allowed) {
            let rest = segments[index..]
                .iter()
                .map(|s| percent_decode(s))
                .collect::<Vec<_>>()
                .join("/");
            params.push((name.clone(), rest));
            return Some(route);
        }
    }

    None
}

/// Decodes `%XX` escapes. Invalid escapes or invalid UTF-8 leave the segment as is.
pub(crate) fn percent_decode(input: &str) -> String {
    if !input.contains('%') {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(routes: &[(&str, &str)]) -> RouteTree {
        let mut tree = RouteTree::default();
        for (i, (method, pattern)) in routes.iter().enumerate() {
            tree.insert(&method.parse().unwrap(), pattern, i).unwrap();
        }
        tree
    }

    fn found(tree: &RouteTree, method: &str, path: &str) -> Option<(usize, Vec<(String, String)>)> {
        match tree.lookup(&method.parse().unwrap(), path) {
            Lookup::Found { route, params } => Some((
                route,
                params
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect(),
            )),
            _ => None,
        }
    }

    #[test]
    fn static_beats_param() {
        let t = tree(&[("GET", "/users/{id}"), ("GET", "/users/me")]);
        assert_eq!(found(&t, "GET", "/users/me").unwrap().0, 1);
        assert_eq!(found(&t, "GET", "/users/42").unwrap().0, 0);
    }

    #[test]
    fn params_are_extracted_and_decoded() {
        let t = tree(&[("GET", "/users/{id}/posts/{slug}")]);
        let (_, params) = found(&t, "GET", "/users/7/posts/hello%20world").unwrap();
        assert_eq!(
            params,
            vec![
                ("id".into(), "7".into()),
                ("slug".into(), "hello world".into())
            ]
        );
    }

    #[test]
    fn backtracks_from_static_to_param() {
        let t = tree(&[("GET", "/files/new/edit"), ("GET", "/files/{id}")]);
        assert_eq!(found(&t, "GET", "/files/new").unwrap().0, 1);
    }

    #[test]
    fn wildcard_captures_the_rest() {
        let t = tree(&[("GET", "/assets/{*path}")]);
        let (_, params) = found(&t, "GET", "/assets/css/app.css").unwrap();
        assert_eq!(params, vec![("path".into(), "css/app.css".into())]);
        assert!(found(&t, "GET", "/assets").is_none());
    }

    #[test]
    fn trailing_slash_is_ignored() {
        let t = tree(&[("GET", "/users")]);
        assert!(found(&t, "GET", "/users/").is_some());
    }

    #[test]
    fn head_falls_back_to_get() {
        let t = tree(&[("GET", "/")]);
        assert!(found(&t, "HEAD", "/").is_some());
    }

    #[test]
    fn method_not_allowed_lists_allowed_methods() {
        let t = tree(&[("GET", "/users"), ("POST", "/users")]);
        match t.lookup(&Method::DELETE, "/users") {
            Lookup::MethodNotAllowed { allowed } => {
                assert_eq!(allowed, vec![Method::GET, Method::HEAD, Method::POST]);
            }
            _ => panic!("expected 405"),
        }
    }

    #[test]
    fn unknown_path_is_not_found() {
        let t = tree(&[("GET", "/users")]);
        assert!(matches!(t.lookup(&Method::GET, "/posts"), Lookup::NotFound));
    }

    #[test]
    fn duplicate_route_is_rejected() {
        let mut t = tree(&[("GET", "/users")]);
        assert!(t
            .insert(&Method::GET, "/users/", 1)
            .unwrap_err()
            .contains("duplicate"));
    }

    #[test]
    fn conflicting_param_names_are_rejected() {
        let mut t = tree(&[("GET", "/users/{id}")]);
        assert!(t.insert(&Method::GET, "/users/{user_id}/posts", 1).is_err());
    }

    #[test]
    fn invalid_patterns_are_rejected() {
        assert!(parse_pattern("/users/:id").unwrap_err().contains("{id}"));
        assert!(parse_pattern("/a/{*rest}/b").is_err());
        assert!(parse_pattern("/file.{ext}").is_err());
        assert!(parse_pattern("/{}").is_err());
    }
}
