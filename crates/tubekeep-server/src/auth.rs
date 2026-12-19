//! Who is asking. Exactly one of two modes, chosen at start (`--auth`), never guessed per request:
//!
//! - [`Auth::Login`] (the default): tubekeep's own accounts and a session cookie ([`crate::login`]). Any
//!   `Remote-User` header is ignored, so nobody can claim a name by sending it.
//! - [`Auth::Proxy`]: a reverse proxy (for example Authelia behind nginx) authenticates and passes the name
//!   in a header. The header is believed only from the `--trusted-proxy` addresses; with none given, from anyone
//!   who can reach the port (said at start), so tubekeep must then only be reachable through the proxy.
//!
//! In both modes, `Authorization: Bearer tk_…` (or TubeArchivist's `Token tk_…`) names an API token instead
//! ([`crate::tokens`]): the browser extension, scripts, plugins. A request that sends one is judged by it alone,
//! and a token's scope may narrow what it can reach ([`TokenScope`]). Any other `Authorization` value (the proxy's
//! own OpenID bearer token, a Basic header) is not ours and is left to the proxy: it does not decide anything here.

use crate::login::{token_digest, token_from_cookies};
use crate::tokens;
use crate::{ApiError, App};
use axum::extract::{ConnectInfo, FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use axum::http::{HeaderName, Method, StatusCode, header};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;
use tubekeep_store::TokenScope;

#[derive(Debug, Clone)]
pub enum Auth {
    Login,
    Proxy(Proxy),
}

#[derive(Debug, Clone)]
pub struct Proxy {
    /// The header the proxy sets (`Remote-User` for Authelia).
    pub header: HeaderName,
    /// Who may download, delete and change settings. Empty = everyone (a single-user setup).
    pub admins: Vec<String>,
    /// Used when the header is missing: for local development only, never behind a proxy.
    pub dev_user: Option<String>,
    /// The addresses the proxy connects from; the header from anywhere else is refused. Empty = from anyone.
    pub trusted: Vec<Cidr>,
}

impl Default for Proxy {
    fn default() -> Proxy {
        Proxy { header: HeaderName::from_static("remote-user"), admins: Vec::new(), dev_user: None, trusted: Vec::new() }
    }
}

/// An address range, `10.88.0.0/16` or one address (`127.0.0.1`, `::1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    net: IpAddr,
    bits: u8,
}

impl Cidr {
    /// Whether `ip` is in the range. An IPv4 address seen as IPv6 (`::ffff:10.0.0.1`, a dual-stack listener)
    /// counts as IPv4.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.net, ip.to_canonical()) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                masked(u128::from(n.to_bits()), self.bits, 32) == masked(u128::from(a.to_bits()), self.bits, 32)
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => masked(n.to_bits(), self.bits, 128) == masked(a.to_bits(), self.bits, 128),
            _ => false,
        }
    }
}

/// The first `bits` of a `width`-bit address.
fn masked(addr: u128, bits: u8, width: u8) -> u128 {
    if bits == 0 { 0 } else { addr >> (width - bits) }
}

impl FromStr for Cidr {
    type Err = String;

    fn from_str(s: &str) -> Result<Cidr, String> {
        let bad = || format!("{s:?} is not an address or a range (10.88.0.0/16, 127.0.0.1, fd00::/8)");
        let (ip, bits) = s.trim().split_once('/').map_or((s.trim(), None), |(a, b)| (a, Some(b)));
        let net: IpAddr = ip.parse().map_err(|_| bad())?;
        let net = net.to_canonical();
        let width = if net.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            Some(b) => b.parse::<u8>().ok().filter(|b| *b <= width).ok_or_else(bad)?,
            None => width,
        };
        Ok(Cidr { net, bits })
    }
}

impl std::fmt::Display for Cidr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.net, self.bits)
    }
}

impl Auth {
    /// One line for the startup log, so a wrong setup is visible at once.
    pub fn describe(&self) -> String {
        match self {
            Auth::Login => "built-in login (accounts: `tubekeep user add`; any Remote-User header is ignored)".to_owned(),
            Auth::Proxy(p) => {
                let admins = if p.admins.is_empty() {
                    "everyone is an administrator".to_owned()
                } else {
                    format!("administrators: {}", p.admins.join(", "))
                };
                let from = if p.trusted.is_empty() {
                    "believed from ANY address (reach tubekeep only through the proxy, or set --trusted-proxy)".to_owned()
                } else {
                    format!("believed only from {}", p.trusted.iter().map(Cidr::to_string).collect::<Vec<_>>().join(", "))
                };
                match &p.dev_user {
                    Some(u) => format!("user from the {} header, else {u:?} (DEVELOPMENT: do not expose) · {from} · {admins}", p.header),
                    None => format!("user from the {} header (requests without it are refused) · {from} · {admins}", p.header),
                }
            }
        }
    }
}

impl Proxy {
    fn is_admin(&self, name: &str) -> bool {
        self.admins.is_empty() || self.admins.iter().any(|a| a == name)
    }

    fn user(&self, name: &str, via: Via) -> User {
        User { admin: self.is_admin(name), name: name.to_owned(), via, scope: TokenScope::Full }
    }

    /// Whether a request from `peer` may name its user in the header. A request with no known peer (a test's
    /// router called directly) counts as the proxy only when no addresses are set.
    fn trusts(&self, peer: Option<IpAddr>) -> bool {
        self.trusted.is_empty() || peer.is_some_and(|ip| self.trusted.iter().any(|c| c.contains(ip)))
    }
}

/// How a request proved who it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Session,
    Proxy,
    Token,
}

/// The signed-in user (a request without one is refused with 401).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct User {
    pub name: String,
    pub admin: bool,
    #[serde(skip)]
    pub via: Via,
    /// What the request may reach: always `Full` except for a scoped token.
    #[serde(skip)]
    pub scope: TokenScope,
}

/// What a `queue` token may reach: adding to the queue, reading it and the runner's state, who it is, and the
/// library's counts (a dashboard tile).
fn scope_allows(scope: TokenScope, method: &Method, path: &str) -> bool {
    match scope {
        TokenScope::Full => true,
        TokenScope::Queue => {
            matches!((method.as_str(), path), ("GET" | "POST", "/api/v1/queue") | ("GET", "/api/v1/tasks" | "/api/v1/me" | "/api/v1/stats"))
        }
    }
}

/// A user who is an administrator (403 otherwise).
#[derive(Debug, Clone)]
pub struct Admin(pub User);

/// A user name: printable, 1–64 characters, no surrounding spaces. From a proxy, anything else is a broken
/// proxy; for an account, it is refused at creation.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 64 && !s.chars().any(char::is_control) && s.trim() == s
}

fn not_signed_in() -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "not signed in")
}

impl FromRequestParts<Arc<App>> for User {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<User, ApiError> {
        let ours = parts.headers.get_all(header::AUTHORIZATION).iter().filter_map(|v| v.to_str().ok()).find_map(tokens::from_authorization);
        if let Some(token) = ours {
            let user = token_user(app, token).await?;
            // Behind `nest`, the request's own path is the original one.
            let path = parts.extensions.get::<OriginalUri>().map_or_else(|| parts.uri.path(), |o| o.0.path());
            if !scope_allows(user.scope, &parts.method, path) {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    format!("this token's scope is {:?}: it may only add to the queue and read it", user.scope.as_str()),
                ));
            }
            return Ok(user);
        }
        match &app.auth {
            Auth::Proxy(p) => match parts.headers.get(&p.header) {
                Some(v) => {
                    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
                    if !p.trusts(peer) {
                        let from = peer.map_or_else(|| "an unknown address".to_owned(), |ip| ip.to_canonical().to_string());
                        return Err(ApiError::new(
                            StatusCode::UNAUTHORIZED,
                            format!("not signed in: the {} header came from {from}, which is not a --trusted-proxy", p.header),
                        ));
                    }
                    match v.to_str() {
                        Ok(name) if valid_name(name) => Ok(p.user(name, Via::Proxy)),
                        _ => Err(ApiError::bad_request(format!("the {} header holds no valid user name", p.header))),
                    }
                }
                None => p.dev_user.as_deref().map(|n| p.user(n, Via::Proxy)).ok_or_else(not_signed_in),
            },
            Auth::Login => {
                let token = parts.headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(token_from_cookies);
                let Some(token) = token else { return Err(not_signed_in()) };
                let digest = token_digest(token);
                let now = tubekeep_jobs::unix_now();
                app.db(move |s| s.session_user(&digest, now))
                    .await?
                    .map(|(name, admin)| User { name, admin, via: Via::Session, scope: TokenScope::Full })
                    .ok_or_else(not_signed_in)
            }
        }
    }
}

/// The owner of an API token. In login mode the account must still exist and its admin flag is read live;
/// in proxy mode the `--proxy-admin` list decides.
async fn token_user(app: &Arc<App>, token: &str) -> Result<User, ApiError> {
    let bad = || ApiError::new(StatusCode::UNAUTHORIZED, "unknown or revoked API token");
    let digest = token_digest(token);
    let now = tubekeep_jobs::unix_now();
    let owner = app.db(move |s| s.token_user(&digest, now)).await?.ok_or_else(bad)?;
    let admin = match &app.auth {
        Auth::Login => owner.admin.ok_or_else(bad)?,
        Auth::Proxy(p) => p.is_admin(&owner.user),
    };
    Ok(User { name: owner.user, admin, via: Via::Token, scope: owner.scope })
}

impl FromRequestParts<Arc<App>> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Admin, ApiError> {
        let user = User::from_request_parts(parts, app).await?;
        if user.admin { Ok(Admin(user)) } else { Err(ApiError::new(StatusCode::FORBIDDEN, "only an administrator can do this")) }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cidr, Proxy, TokenScope, scope_allows, valid_name};
    use axum::http::Method;

    #[test]
    fn names() {
        assert!(valid_name("alex") && valid_name("jörg") && valid_name("a b"));
        assert!(!valid_name("") && !valid_name(" alex") && !valid_name("a\nb") && !valid_name(&"x".repeat(65)));
    }

    #[test]
    fn address_ranges() {
        let c = |s: &str| s.parse::<Cidr>().expect(s);
        let ip = |s: &str| s.parse().expect(s);
        assert!(c("10.88.0.0/16").contains(ip("10.88.3.4")) && !c("10.88.0.0/16").contains(ip("10.89.0.1")));
        assert!(c("10.88.0.0/16").contains(ip("::ffff:10.88.0.7")), "IPv4 seen by a dual-stack listener");
        assert!(c("127.0.0.1").contains(ip("127.0.0.1")) && !c("127.0.0.1").contains(ip("127.0.0.2")));
        assert!(c("0.0.0.0/0").contains(ip("192.0.2.1")) && !c("0.0.0.0/0").contains(ip("::1")));
        assert!(c("fd00::/8").contains(ip("fd12::1")) && c("::1").contains(ip("::1")));
        assert_eq!(c("10.88.1.2/16").to_string(), "10.88.1.2/16");
        for bad in ["10.0.0.0/33", "nope", "10.0.0/8", "::/129", ""] {
            assert!(bad.parse::<Cidr>().is_err(), "{bad}");
        }
        let p = Proxy { trusted: vec![c("10.88.0.0/16")], ..Proxy::default() };
        assert!(p.trusts(Some(ip("10.88.0.2"))) && !p.trusts(Some(ip("10.0.0.2"))) && !p.trusts(None));
        assert!(Proxy::default().trusts(None), "no list: anyone (said at start)");
    }

    #[test]
    fn queue_tokens_reach_only_the_queue() {
        let q = TokenScope::Queue;
        assert!(scope_allows(q, &Method::POST, "/api/v1/queue") && scope_allows(q, &Method::GET, "/api/v1/tasks"));
        assert!(scope_allows(q, &Method::GET, "/api/v1/stats"), "the counts, for a dashboard tile");
        assert!(!scope_allows(q, &Method::DELETE, "/api/v1/videos/x") && !scope_allows(q, &Method::GET, "/media/x"));
        assert!(!scope_allows(q, &Method::POST, "/api/v1/tasks/stop") && !scope_allows(q, &Method::DELETE, "/api/v1/queue/x"));
        assert!(scope_allows(TokenScope::Full, &Method::DELETE, "/api/v1/videos/x"));
    }
}
