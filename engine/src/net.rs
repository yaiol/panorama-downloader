//! The one place that talks to the network: a GET with a timeout, retries that back off, and a stop flag that
//! is honoured between every wait.

use crate::error::{ErrKind, PanoError};
use crate::meta::is_throttle;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A browser's own identity: the service answers a browser, not a library.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

/// Waits before the first, second and third retry of a failed request.
const BACKOFF: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8)];

pub struct Net {
    agent: ureq::Agent,
    /// Follows no redirect by itself: a short link is walked one hop at a time (see `resolve_short`).
    hops: ureq::Agent,
    cookie: Option<String>,
}

/// The addresses a cookie is ever sent to: the Maps ones (any under this one) …
const COOKIE_ADDRESS: &str = "https://www.google.com/maps/";

/// … and the list of the signed-in accounts (this one alone, see `ask_accounts`).
pub const ACCOUNTS_ADDRESS: &str = "https://accounts.google.com/ListAccounts?gpsia=1&source=ChromiumBrowser&json=standard";

/// How many redirects a short link may take before it is given up on.
const MAX_HOPS: usize = 6;

impl Default for Net {
    fn default() -> Self {
        Self::new(Duration::from_secs(120))
    }
}

impl Net {
    /// `timeout` bounds one whole request (setting `tileAbortTimeout`).
    pub fn new(timeout: Duration) -> Self {
        let config = ureq::Agent::config_builder().http_status_as_error(false).user_agent(USER_AGENT).timeout_global(Some(timeout)).build();
        let hops = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(USER_AGENT)
            .timeout_global(Some(timeout))
            .build();
        Self { agent: ureq::Agent::new_with_config(config), hops: ureq::Agent::new_with_config(hops), cookie: None }
    }

    /// Where one address sends the browser next: the `Location` of a redirect, or `None` for any other answer.
    fn location_of(&self, url: &str) -> Result<Option<String>, PanoError> {
        let response = self.hops.get(url).call().map_err(|e| PanoError::new(ErrKind::Network, e.to_string()))?;
        if !response.status().is_redirection() {
            return Ok(None);
        }
        Ok(response.headers().get("location").and_then(|v| v.to_str().ok()).map(|loc| absolute(url, loc)))
    }

    /// The address a short link leads to, as soon as one hop of the chain holds a panorama ID (`holds_id` says so),
    /// or `None` when the chain ends or runs too long without one. Nothing is downloaded: only the redirects are read.
    pub fn resolve_short(&self, url: &str, abort: &AtomicBool, holds_id: impl Fn(&str) -> bool) -> Result<Option<String>, PanoError> {
        follow(url, |u| {
            if abort.load(Ordering::Relaxed) { Err(PanoError::aborted()) } else { self.location_of(u) }
        }, holds_id)
    }

    /// Send this `Cookie` header with the requests to the Maps address (and only those): the signed-in session.
    pub fn with_cookie(mut self, cookie: Option<String>) -> Self {
        self.cookie = cookie;
        self
    }

    /// The accounts of a session, as Google answers its own browser: one request, no retry, and a redirect is not
    /// followed. `None` for anything but a 200 answer. `cookie` is the header for `ACCOUNTS_ADDRESS`.
    pub fn ask_accounts(&self, cookie: &str) -> Option<String> {
        let mut response = self
            .hops
            .post(ACCOUNTS_ADDRESS)
            .header("Cookie", cookie)
            .header("Origin", "https://www.google.com")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(" ")
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        response.body_mut().with_config().limit(1024 * 1024).read_to_string().ok()
    }

    /// One request, no retry. The status and the whole body.
    pub fn get_once(&self, url: &str) -> Result<(u16, Vec<u8>), PanoError> {
        let mut request = self.agent.get(url);
        if let Some(cookie) = self.cookie.as_deref().filter(|_| url.starts_with(COOKIE_ADDRESS)) {
            request = request.header("Cookie", cookie);
        }
        let mut response = request.call().map_err(|e| PanoError::new(ErrKind::Network, e.to_string()))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| PanoError::new(ErrKind::Network, e.to_string()))?;
        Ok((status, body))
    }

    /// The text of a page that must answer 200: a throttle and a bad status are told apart, a failed connection is retried.
    pub fn get_text(&self, url: &str, abort: &AtomicBool) -> Result<String, PanoError> {
        let mut last = PanoError::new(ErrKind::Network, "");
        for attempt in 0..=BACKOFF.len() {
            if abort.load(Ordering::Relaxed) {
                return Err(PanoError::aborted());
            }
            match self.get_once(url) {
                Ok((200, body)) => return Ok(String::from_utf8_lossy(&body).into_owned()),
                Ok((status, body)) => {
                    let text = String::from_utf8_lossy(&body);
                    if is_throttle(status, &text) {
                        return Err(PanoError::new(ErrKind::TooManyRequests, format!("status {status}")));
                    }
                    last = PanoError::new(ErrKind::BadStatus, format!("status {status}"));
                    if status < 500 {
                        return Err(last);
                    }
                }
                Err(e) => last = e,
            }
            if attempt < BACKOFF.len() && sleep(BACKOFF[attempt], abort) {
                return Err(PanoError::aborted());
            }
        }
        Err(last)
    }

    /// A tile's bytes. A missing tile (404) and a throttle are answers, not accidents, so they are not retried.
    pub fn get_tile(&self, url: &str, abort: &AtomicBool) -> Result<Vec<u8>, PanoError> {
        let mut last = PanoError::new(ErrKind::Tiles, "");
        for attempt in 0..=BACKOFF.len() {
            if abort.load(Ordering::Relaxed) {
                return Err(PanoError::aborted());
            }
            match self.get_once(url) {
                Ok((200, body)) => return Ok(body),
                Ok((429, _)) => return Err(PanoError::new(ErrKind::TooManyRequests, "status 429")),
                Ok((404, _)) => return Err(PanoError::new(ErrKind::Tiles, "tile not found (404)")),
                Ok((status, _)) => last = PanoError::new(ErrKind::Tiles, format!("tile request failed (status {status})")),
                Err(e) => last = PanoError::new(ErrKind::Tiles, e.detail),
            }
            if attempt < BACKOFF.len() && sleep(BACKOFF[attempt], abort) {
                return Err(PanoError::aborted());
            }
        }
        Err(last)
    }
}

/// A redirect's `Location` made absolute: it may be a whole address, a path on the same host, or a path beside the old one.
fn absolute(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_owned();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let host = rest.split('/').next().unwrap_or("");
    if let Some(path) = location.strip_prefix("//") {
        return format!("{scheme}://{path}");
    }
    if location.starts_with('/') {
        return format!("{scheme}://{host}{location}");
    }
    let dir = rest.split(['?', '#']).next().unwrap_or("").rsplit_once('/').map_or(host, |(d, _)| d);
    format!("{scheme}://{dir}/{location}")
}

/// Walk a chain of redirects from `start`. `next` gives the address one hop leads to (`None` = the chain ends);
/// the first address (the start included) for which `holds_id` is true is the answer.
fn follow(start: &str, mut next: impl FnMut(&str) -> Result<Option<String>, PanoError>, holds_id: impl Fn(&str) -> bool) -> Result<Option<String>, PanoError> {
    let mut at = start.to_owned();
    for _ in 0..=MAX_HOPS {
        match next(&at)? {
            Some(to) if holds_id(&to) => return Ok(Some(to)),
            Some(to) => at = to,
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// Wait `d`, looking at the stop flag every 100 ms. True when stopped.
pub fn sleep(d: Duration, abort: &AtomicBool) -> bool {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if abort.load(Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100).min(end.saturating_duration_since(Instant::now())));
    }
    abort.load(Ordering::Relaxed)
}

/// A number in `from..=to`: the delays are random inside a range so a run does not tick like a clock.
pub fn between(from: f32, to: f32) -> f32 {
    static STATE: AtomicU64 = AtomicU64::new(0);
    let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
    if hi <= lo {
        return lo;
    }
    let mut x = STATE.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x9E37_79B9, |d| d.as_nanos() as u64) | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    lo + (hi - lo) * ((x >> 11) as f32 / (1u64 << 53) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_random_delay_stays_in_its_range() {
        for _ in 0..200 {
            let v = between(1.0, 3.0);
            assert!((1.0..=3.0).contains(&v), "{v}");
        }
        assert_eq!(between(2.0, 2.0), 2.0);
        assert!((1.0..=5.0).contains(&between(5.0, 1.0)), "a reversed range still works");
    }

    #[test]
    fn a_redirect_target_is_made_absolute() {
        assert_eq!(absolute("https://a.example/x/y?q=1", "https://b.example/z"), "https://b.example/z");
        assert_eq!(absolute("https://a.example/x/y?q=1", "/z?k=2"), "https://a.example/z?k=2");
        assert_eq!(absolute("https://a.example/x/y?q=1", "z"), "https://a.example/x/z");
        assert_eq!(absolute("https://a.example/x", "//c.example/p"), "https://c.example/p");
    }

    #[test]
    fn a_chain_is_followed_until_a_hop_holds_an_id() {
        let chain = |u: &str| -> Result<Option<String>, PanoError> {
            Ok(match u {
                "https://short/x" => Some("https://consent/m?step=2".to_owned()),
                "https://consent/m?step=2" => Some("https://maps/@1,2,3a/data=!1sPANO".to_owned()),
                _ => None,
            })
        };
        let got = follow("https://short/x", chain, |u| u.contains("!1sPANO")).unwrap();
        assert_eq!(got.as_deref(), Some("https://maps/@1,2,3a/data=!1sPANO"));
    }

    #[test]
    fn a_chain_that_ends_or_loops_gives_nothing_and_a_failure_stops_it() {
        assert_eq!(follow("https://a", |_| Ok(None), |_| true).unwrap(), None);
        let mut hops = 0;
        let looped = follow("https://a", |u| { hops += 1; Ok(Some(format!("{u}/b"))) }, |_| false).unwrap();
        assert_eq!(looped, None);
        assert_eq!(hops, MAX_HOPS + 1);
        let failed = follow("https://a", |_| Err(PanoError::new(ErrKind::Network, "down")), |_| true).unwrap_err();
        assert_eq!(failed.kind, ErrKind::Network);
    }

    #[test]
    fn a_wait_ends_at_once_when_stopped() {
        let stop = AtomicBool::new(true);
        let t = Instant::now();
        assert!(sleep(Duration::from_secs(30), &stop));
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
