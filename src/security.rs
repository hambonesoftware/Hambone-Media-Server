//! Transport policy, exact trusted origins, response headers and local login limits.
use crate::{cookie_token, ApiError};
use anyhow::{bail, Context};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, uri::Authority, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Router,
};
use axum_server::tls_rustls::RustlsConfig;
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);
const LOGIN_PER_IP: u32 = 8;
const LOGIN_GLOBAL: u32 = 64;
const MAX_TRACKED_IPS: usize = 256;

#[derive(Clone)]
pub struct Security {
    addr: SocketAddr,
    https: bool,
    hosts: Arc<HashSet<String>>,
    attempts: Arc<Mutex<LoginAttempts>>,
}
#[derive(Clone, Copy, Debug)]
struct Counter {
    started: Instant,
    used: u32,
}
impl Counter {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            used: 0,
        }
    }
    fn refresh(&mut self, now: Instant) {
        if now.saturating_duration_since(self.started) >= ATTEMPT_WINDOW {
            *self = Self::new(now);
        }
    }
}
#[derive(Debug)]
struct LoginAttempts {
    global: Counter,
    peers: HashMap<IpAddr, Counter>,
}
impl LoginAttempts {
    fn new(now: Instant) -> Self {
        Self {
            global: Counter::new(now),
            peers: HashMap::new(),
        }
    }
    fn allow(&mut self, peer: IpAddr, now: Instant) -> bool {
        self.global.refresh(now);
        self.peers
            .retain(|_, c| now.saturating_duration_since(c.started) < ATTEMPT_WINDOW);
        if self.global.used >= LOGIN_GLOBAL
            || (!self.peers.contains_key(&peer) && self.peers.len() >= MAX_TRACKED_IPS)
        {
            return false;
        }
        let ip = self.peers.entry(peer).or_insert_with(|| Counter::new(now));
        ip.refresh(now);
        if ip.used >= LOGIN_PER_IP {
            return false;
        }
        ip.used += 1;
        self.global.used += 1;
        true
    }
}

fn permitted_bind(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_loopback() || ip.is_private()
            // Shared address space reserved for private overlay/VPN networks.
            || (ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}
fn validated_host(host: &str) -> anyhow::Result<String> {
    if host.is_empty() || host.contains('@') || !host.is_ascii() || host.contains('*') {
        bail!("Host must be an exact ASCII hostname or IP (no port, user-info or wildcard)");
    }
    let authority: Authority = host.parse().context("Invalid host")?;
    if authority.port().is_some() || authority.host() != host {
        bail!("Host must not include a port; use --port instead");
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<IpAddr>().is_err()
        && (host.len() > 253
            || !host.split('.').all(|s| {
                !s.is_empty()
                    && s.len() <= 63
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            }))
    {
        bail!("Host is not a valid DNS name or IP address");
    }
    Ok(host.to_ascii_lowercase())
}
impl Security {
    pub fn new(bind: IpAddr, port: u16, https: bool, hosts: Vec<String>) -> anyhow::Result<Self> {
        if port == 0 {
            bail!("Choose a nonzero port");
        }
        if !permitted_bind(bind) {
            bail!("Bind only to a specific loopback, private LAN or private VPN address; wildcard/public binds are not supported");
        }
        if !bind.is_loopback() && !https {
            bail!("Non-loopback binding requires a certificate and private key (HTTPS)");
        }
        if !https && !hosts.is_empty() {
            bail!("Custom trusted hosts require HTTPS");
        }
        if https && hosts.is_empty() {
            bail!("HTTPS requires at least one --host (certificate hostname or IP)");
        }
        if hosts.len() > 16 {
            bail!("At most 16 trusted hosts are supported");
        }
        let mut allowed = HashSet::new();
        if https {
            for host in hosts {
                allowed.insert(validated_host(&host)?);
            }
        } else {
            allowed.insert("localhost".into());
            allowed.insert(bind.to_string());
            if bind == IpAddr::V6(std::net::Ipv6Addr::LOCALHOST) {
                allowed.insert("[::1]".into());
            }
        }
        Ok(Self {
            addr: SocketAddr::new(bind, port),
            https,
            hosts: Arc::new(allowed),
            attempts: Arc::new(Mutex::new(LoginAttempts::new(Instant::now()))),
        })
    }
    #[cfg(test)]
    pub fn loopback() -> Self {
        Self::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8096, false, vec![]).unwrap()
    }
    fn scheme(&self) -> &'static str {
        if self.https {
            "https"
        } else {
            "http"
        }
    }
    fn default_port(&self) -> u16 {
        if self.https {
            443
        } else {
            80
        }
    }
    fn origin_for(&self, authority: &str) -> Option<String> {
        if authority.contains('@') || !authority.is_ascii() {
            return None;
        }
        let a: Authority = authority.parse().ok()?;
        let host = a.host().to_ascii_lowercase();
        if !self.hosts.contains(&host) {
            return None;
        }
        let explicit = format!("{host}:{}", self.addr.port());
        let default = self.addr.port() == self.default_port();
        // Match canonical authority literally (case-insensitive hostname only).
        // Reject malformed ports, leading zeros, aliases and ports other than the listener.
        if !authority.eq_ignore_ascii_case(&explicit)
            && !(default && authority.eq_ignore_ascii_case(&host))
        {
            return None;
        }
        let canonical = if default { host } else { explicit };
        Some(format!("{}://{}", self.scheme(), canonical))
    }

    fn request_origin(&self, req: &Request) -> Option<String> {
        let host = single_header(req.headers(), header::HOST).ok()?;
        let header_origin = match host {
            Some(host) => Some(self.origin_for(host)?),
            None => None,
        };
        // HTTP/2 uses :authority rather than a Host header.
        if req.uri().scheme_str().is_some_and(|s| s != self.scheme()) {
            return None;
        }
        let uri_origin = match req.uri().authority() {
            Some(authority) => Some(self.origin_for(authority.as_str())?),
            None => None,
        };
        if header_origin.is_some() && uri_origin.is_some() && header_origin != uri_origin {
            return None;
        }
        header_origin.or(uri_origin)
    }

    fn allow_login(&self, req: &Request) -> bool {
        // Never trust X-Forwarded-For / Forwarded: the direct socket is authoritative.
        // Missing peer information occurs only in service-unit tests; use single shared loopback bucket.
        let peer = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip())
            .unwrap_or(Ipv4Addr::LOCALHOST.into())
            .to_canonical();
        self.attempts
            .lock()
            .map(|mut limits| limits.allow(peer, Instant::now()))
            .unwrap_or(false)
    }
}

fn single_header(headers: &HeaderMap, name: header::HeaderName) -> Result<Option<&str>, ()> {
    let mut vals = headers.get_all(name).iter();
    let first = vals
        .next()
        .map(|v| v.to_str().map_err(|_| ()))
        .transpose()?;
    if vals.next().is_some() {
        return Err(());
    }
    Ok(first)
}

pub async fn middleware(State(policy): State<Security>, request: Request, next: Next) -> Response {
    let result = match policy.request_origin(&request) {
        None => ApiError::new(StatusCode::FORBIDDEN, "Trusted host required").into_response(),
        Some(origin) => {
            let h = request.headers();
            let declared = single_header(h, header::ORIGIN);
            let same_origin = matches!(declared, Ok(Some(s)) if s == origin);
            let bad_origin = !matches!(declared, Ok(None)) && !same_origin;
            let unsafe_method = !matches!(
                *request.method(),
                Method::GET | Method::HEAD | Method::OPTIONS
            );
            let unauthorized_browser_mutation =
                unsafe_method && cookie_token(h).is_some() && !same_origin;
            if bad_origin || unauthorized_browser_mutation {
                ApiError::new(StatusCode::FORBIDDEN, "Same-origin request required").into_response()
            } else if request.method() == Method::POST
                && request.uri().path() == "/api/auth/login"
                && !policy.allow_login(&request)
            {
                let mut response = ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Too many login attempts; retry in one minute",
                )
                .into_response();
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
                response
            } else {
                next.run(request).await
            }
        }
    };
    response_headers(result, policy.https)
}

fn response_headers(mut response: Response, https: bool) -> Response {
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self' blob:; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    if https {
        // Login/logout use the same cookie builder as loopback, but transport layer
        // always marks every emitted cookie Secure for HTTPS.
        let cookies: Vec<HeaderValue> = h
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| {
                let s = v.to_str().ok()?;
                if s.split(';')
                    .skip(1)
                    .any(|attr| attr.trim().eq_ignore_ascii_case("secure"))
                {
                    Some(v.clone())
                } else {
                    HeaderValue::from_str(&format!("{s}; Secure")).ok()
                }
            })
            .collect();
        h.remove(header::SET_COOKIE);
        for cookie in cookies {
            h.append(header::SET_COOKIE, cookie);
        }
    }
    response
}

/// The native tray may request normal shutdown with a private, unique
/// local marker. No network endpoint or arbitrary file writes are involved.
/// Direct server use continues to stop on Ctrl+C.
async fn tray_shutdown_marker() {
    let Some(path) = std::env::var_os("HAMBONE_TRAY_STOP_FILE").map(PathBuf::from) else {
        std::future::pending::<()>().await;
        return;
    };
    let valid = path.is_absolute()
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            n.starts_with("tray-stop-")
                && n.ends_with(".signal")
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        });
    if !valid {
        std::future::pending::<()>().await;
        return;
    }
    loop {
        if tokio::fs::symlink_metadata(&path)
            .await
            .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink())
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
async fn console_shutdown_signal() {
    // A GUI-launched hidden Windows child may have no console signal handler.
    // Handler setup failure must not masquerade as a shutdown request.
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}
async fn shutdown_signal() {
    tokio::select! {
        _ = console_shutdown_signal() => {},
        _ = tray_shutdown_marker() => {},
    }
}

/// Start exactly one listener. TLS requires operator-provided trusted certificate/key.
/// There is no HTTP fallback, proxy-header trust, redirect listener, UPnP, or port forwarding.
pub async fn serve(
    app: Router,
    policy: Security,
    cert: Option<PathBuf>,
    key: Option<PathBuf>,
) -> anyhow::Result<()> {
    if let (Some(cert), Some(key)) = (cert, key) {
        let tls = RustlsConfig::from_pem_file(cert, key)
            .await
            .context("Load HTTPS certificate/private key")?;
        // Bind first so startup failures never print a misleading ready URL.
        let listener = std::net::TcpListener::bind(policy.addr)?;
        listener.set_nonblocking(true)?;
        let handle = axum_server::Handle::new();
        let stop = handle.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            stop.graceful_shutdown(Some(Duration::from_secs(5)));
        });
        println!(
            "Hambone Media Server on HTTPS {} (trusted hosts: {:?}); Ctrl+C to stop.",
            policy.addr, policy.hosts
        );
        axum_server::from_tcp_rustls(listener, tls)?
            .handle(handle)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await?;
    } else {
        if policy.https {
            bail!("HTTPS certificate and key are required");
        }
        let listener = tokio::net::TcpListener::bind(policy.addr).await?;
        println!(
            "Hambone Media Server at http://{} (loopback only); Ctrl+C to stop.",
            policy.addr
        );
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async {
            shutdown_signal().await;
        })
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_policy_is_explicit() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(Security::new(ip("192.168.1.5"), 8096, false, vec![]).is_err());
        assert!(Security::new(ip("0.0.0.0"), 8096, true, vec!["media.test".into()]).is_err());
        assert!(Security::new(ip("8.8.8.8"), 8096, true, vec!["media.test".into()]).is_err());
        assert!(Security::new(ip("192.168.1.5"), 8096, true, vec![]).is_err());
        assert!(Security::new(ip("192.168.1.5"), 8096, true, vec!["*.test".into()]).is_err());
        assert!(Security::new(
            ip("192.168.1.5"),
            8096,
            true,
            vec!["media.test:8096".into()]
        )
        .is_err());
        let tls = Security::new(ip("192.168.1.5"), 8443, true, vec!["Media.test".into()]).unwrap();
        assert_eq!(
            tls.origin_for("media.test:8443").as_deref(),
            Some("https://media.test:8443")
        );
        assert!(tls.origin_for("attacker.test:8443").is_none());
        assert!(tls.origin_for("media.test").is_none());
        assert!(tls.origin_for("media.test:9999").is_none());
        assert!(tls.origin_for("admin@media.test:8443").is_none());
        assert!(tls.origin_for("media.test:wrong").is_none());
        assert!(Security::loopback().origin_for("localhost:8096").is_some());
    }

    #[test]
    fn login_limits_bound_attempts_and_recover() {
        let start = Instant::now();
        let mut counters = LoginAttempts::new(start);
        let client = "192.168.1.2".parse().unwrap();
        for _ in 0..LOGIN_PER_IP {
            assert!(counters.allow(client, start));
        }
        assert!(!counters.allow(client, start));
        assert!(counters.allow("192.168.1.3".parse().unwrap(), start));
        assert!(counters.allow(client, start + ATTEMPT_WINDOW));
        let mut c = LoginAttempts::new(start);
        for i in 1..=LOGIN_GLOBAL {
            assert!(c.allow(IpAddr::V4(Ipv4Addr::new(192, 168, 1, i as u8)), start));
        }
        assert!(!c.allow("192.168.2.1".parse().unwrap(), start));
    }
}
