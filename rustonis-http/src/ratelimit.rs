//! Per-IP sliding-window rate limiting middleware.
//!
//! ```rust,ignore
//! router
//!     .group("/api", |r| { r.get("/hello", hello); })
//!     .middleware(RateLimit::new(100, Duration::from_secs(60)));
//! ```
//!
//! The client is identified by `ctx.request().ip()`: the socket address, or the
//! forwarded address only behind a trusted proxy. A client cannot escape the limit
//! by forging `X-Forwarded-For`.

use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use http::{header, HeaderValue};

use crate::{
    context::HttpContext,
    error::AppError,
    handler::BoxFuture,
    middleware::{Middleware, Next},
    response::{IntoResponse, Response},
};

/// Above this many tracked IPs, idle entries are swept to bound memory.
const SWEEP_THRESHOLD: usize = 10_000;

/// Allows at most `max_requests` per `window` for each client IP.
/// Clones share the same counters.
#[derive(Clone)]
pub struct RateLimit {
    max_requests: usize,
    window: Duration,
    state: Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>,
}

impl RateLimit {
    pub fn new(max_requests: usize, window: Duration) -> Self {
        Self {
            max_requests,
            window,
            state: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<IpAddr, VecDeque<Instant>>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `Ok` if the request is allowed, otherwise the time until a slot frees up.
    fn check(&self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut map = self.lock();

        if map.len() > SWEEP_THRESHOLD {
            let window = self.window;
            map.retain(|_, hits| hits.back().is_some_and(|t| now.duration_since(*t) < window));
        }

        let hits = map.entry(ip).or_default();
        while hits
            .front()
            .is_some_and(|t| now.duration_since(*t) >= self.window)
        {
            hits.pop_front();
        }

        if hits.len() < self.max_requests {
            hits.push_back(now);
            Ok(())
        } else {
            // With `max_requests == 0` there is no hit to wait for: a full window.
            let retry_after = hits.front().map_or(self.window, |oldest| {
                self.window.saturating_sub(now.duration_since(*oldest))
            });
            Err(retry_after)
        }
    }
}

impl Middleware for RateLimit {
    fn handle(&self, ctx: HttpContext, next: Next) -> BoxFuture<Response> {
        match self.check(ctx.request().ip(), Instant::now()) {
            Ok(()) => Box::pin(next.run(ctx)),
            Err(retry_after) => {
                let mut res = AppError::too_many_requests("Rate limit exceeded. Please slow down.")
                    .into_response();
                let secs = retry_after.as_secs() + u64::from(retry_after.subsec_nanos() > 0);
                res.headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from(secs.max(1)));
                Box::pin(async move { res })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn allows_up_to_the_limit_then_refuses() {
        let limit = RateLimit::new(2, Duration::from_secs(60));
        let now = Instant::now();
        assert!(limit.check(ip("1.1.1.1"), now).is_ok());
        assert!(limit.check(ip("1.1.1.1"), now).is_ok());
        assert!(limit.check(ip("1.1.1.1"), now).is_err());
    }

    #[test]
    fn zero_limit_refuses_without_panicking() {
        let limit = RateLimit::new(0, Duration::from_secs(30));
        let retry = limit.check(ip("1.1.1.1"), Instant::now()).unwrap_err();
        assert_eq!(retry, Duration::from_secs(30));
    }

    #[test]
    fn ips_have_independent_counters() {
        let limit = RateLimit::new(1, Duration::from_secs(60));
        let now = Instant::now();
        assert!(limit.check(ip("1.1.1.1"), now).is_ok());
        assert!(limit.check(ip("2.2.2.2"), now).is_ok());
    }

    #[test]
    fn window_expiry_frees_slots() {
        let limit = RateLimit::new(1, Duration::from_secs(10));
        let start = Instant::now();
        assert!(limit.check(ip("1.1.1.1"), start).is_ok());
        let retry = limit
            .check(ip("1.1.1.1"), start + Duration::from_secs(4))
            .unwrap_err();
        assert_eq!(retry, Duration::from_secs(6));
        assert!(limit
            .check(ip("1.1.1.1"), start + Duration::from_secs(10))
            .is_ok());
    }
}
