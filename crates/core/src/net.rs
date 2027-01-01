use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use sha2::{Digest, Sha256};

/// A download that receives nothing for this long has stalled.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a waiting download checks for cancellation.
const CANCEL_POLL: Duration = Duration::from_millis(250);

/// The HTTP status the server refused a request with, if that's what `e` is.
pub fn refused_with(e: &anyhow::Error) -> Option<u16> {
    match cause(e) {
        Some(ureq::Error::StatusCode(status)) => Some(*status),
        _ => None,
    }
}

/// Whether `e` is the server saying the resource doesn't exist or isn't
/// available (a 4xx status), as opposed to a failure worth retrying, which
/// being told to slow down is too (429, or 408 for a request that took long).
pub fn is_client_error(e: &anyhow::Error) -> bool {
    refused_with(e).is_some_and(|status| (400..=499).contains(&status) && status != 408 && status != 429)
}

/// The HTTP client's own error behind `e`, in plain words by now (`failed`)
/// or not.
fn cause(e: &anyhow::Error) -> Option<&ureq::Error> {
    e.chain().find_map(|c| c.downcast_ref().or_else(|| c.downcast_ref::<Failed>().map(|failed| &failed.cause)))
}

/// The error for a request that failed while `doing` something: why, in
/// plain words where it's the connection's or the server's trouble
/// (`plainly`), what the client says of it going to stderr; else both.
pub(crate) fn failed(doing: &str, e: ureq::Error) -> anyhow::Error {
    let Some(says) = plainly(&e) else { return anyhow::Error::new(e).context(doing.to_string()) };
    eprintln!("{doing}: {e}");
    Failed { says, cause: e }.into()
}

/// A request that failed for a reason with plain words (`failed`).
#[derive(Debug)]
struct Failed {
    says: String,
    /// Not its `source`, whose words would be shown after its own (`{:#}`):
    /// `cause` finds it.
    cause: ureq::Error,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.says)
    }
}

impl std::error::Error for Failed {}

/// A plain sentence for a request that failed for the connection or the
/// server, the same as for yt-dlp's (`fetch::clean_error`).
fn plainly(e: &ureq::Error) -> Option<String> {
    let says = match e {
        ureq::Error::Io(e) if e.kind() == io::ErrorKind::InvalidData && e.to_string().contains("certificate") => {
            crate::fetch::NOT_THE_SITE
        }
        ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => {
            crate::fetch::NO_CONNECTION
        }
        ureq::Error::ConnectProxyFailed(_) => "The proxy this computer is set to use didn't let VODscribe through.",
        ureq::Error::StatusCode(429) => "The site is limiting downloads right now. Try again in a little while.",
        ureq::Error::StatusCode(500..=599) => "The site is having problems right now. Try again later.",
        ureq::Error::Other(e) if e.is::<UnusableProxy>() => return Some(e.to_string()),
        _ => return None,
    };
    Some(says.into())
}

/// `ask`'s answer, or `Canceled` within `CANCEL_POLL` of `cancel` being set.
/// A request blocks till the site answers, so it's made on a thread of its
/// own, which a stop leaves to end with the request, at its answer or its
/// limits.
pub(crate) fn unless_canceled<T: Send + 'static>(
    cancel: &AtomicBool,
    ask: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(ask());
    });
    while !cancel.load(Ordering::Relaxed) {
        match rx.recv_timeout(CANCEL_POLL) {
            Ok(answer) => return answer,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => bail!("the request crashed"),
        }
    }
    Err(crate::Canceled.into())
}

/// What a site's API answers at `url`, POSTed `json` (or a GET, without): its
/// status, and its body, at most `max` bytes. An error once nothing has come
/// for `STALL_TIMEOUT`: the shared client's own limit on a body is for
/// downloads, and a site gone quiet halfway would hold whoever asked for hours.
pub(crate) fn ask(url: &str, json: Option<String>, headers: &[(&str, &str)], max: u64) -> Result<(u16, String)> {
    let answer = match json {
        Some(json) => {
            let mut request = agent().post(url).header("Content-Type", "application/json");
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let request = request.config().http_status_as_error(false).timeout_per_read(Some(STALL_TIMEOUT)).build();
            request.send(json)
        }
        None => {
            let mut request = agent().get(url);
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            request.config().http_status_as_error(false).timeout_per_read(Some(STALL_TIMEOUT)).build().call()
        }
    };
    let read = answer.and_then(|mut answer| {
        let status = answer.status().as_u16();
        let body = answer.body_mut().with_config().limit(max).read_to_string();
        // A refusal is told by its status; its body may say more.
        Ok((status, if status == 200 { body? } else { body.unwrap_or_default() }))
    });
    read.map_err(|e| failed(&format!("ask {}", redact(url)), e))
}

/// Whether `e` is the connection lost, or never made (offline, a dead
/// connection), as opposed to a server's answer, a file that didn't match
/// or the disk.
pub fn is_connection_lost(e: &anyhow::Error) -> bool {
    use io::ErrorKind::{
        BrokenPipe, ConnectionAborted, ConnectionRefused, ConnectionReset, HostUnreachable, InvalidData, NetworkDown,
        NetworkUnreachable, NotConnected, TimedOut, UnexpectedEof,
    };
    let asking = |e: &ureq::Error| match e {
        ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => true,
        // Any but a refused certificate: a name that can't be looked up has no kind of its own.
        ureq::Error::Io(e) => e.kind() != InvalidData,
        _ => false,
    };
    let reading = |e: &io::Error| {
        matches!(
            e.kind(),
            BrokenPipe
                | ConnectionAborted
                | ConnectionRefused
                | ConnectionReset
                | HostUnreachable
                | NetworkDown
                | NetworkUnreachable
                | NotConnected
                | TimedOut
                | UnexpectedEof
        ) || e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()).is_some_and(asking)
    };
    e.chain().any(|c| {
        c.downcast_ref::<ureq::Error>().is_some_and(asking) || c.downcast_ref::<io::Error>().is_some_and(reading)
    })
}

/// Whether `e` is a file that arrived and didn't match what it's pinned to.
pub fn is_damaged(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Damaged>())
}

/// `url` without its query string, which can hold signed tokens, for error messages.
fn redact(url: &str) -> &str {
    url.split_once('?').map_or(url, |(base, _)| base)
}

/// The shared HTTP client. Connecting and receiving headers time out; the
/// body has a generous overall limit, since stalls are caught by `get`.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let config = config(|name| std::env::var_os(name))
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(6 * 60 * 60)))
            // Tests serve plain HTTP from localhost.
            .https_only(!cfg!(test))
            .build();
        client(config)
    })
}

/// What every HTTP client's settings start from. Requests go through the proxy
/// that `var`, the environment, names, an HTTP or a SOCKS one, if any. One
/// that can't be used fails them all (`UnusableProxy`): the client would go
/// past it, and connect directly.
pub(crate) fn config(
    var: impl Fn(&str) -> Option<OsString>,
) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    let config = ureq::Agent::config_builder();
    match unusable_proxy(var) {
        Some(proxy) => config.middleware(proxy),
        None => config,
    }
}

/// The variable whose proxy the client would take, if it can't be used. The
/// client takes the first of these that it can (`ureq::Proxy::try_from_env`),
/// so the first that's set has to be one it can.
fn unusable_proxy(var: impl Fn(&str) -> Option<OsString>) -> Option<UnusableProxy> {
    const NAMES: [&str; 6] = ["ALL_PROXY", "all_proxy", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];
    let set = |name| Some((name, var(name).filter(|proxy| !proxy.is_empty())?));
    let (name, proxy) = NAMES.into_iter().find_map(set)?;
    let usable = proxy.to_str().is_some_and(|proxy| ureq::Proxy::new(proxy).is_ok());
    (!usable).then_some(UnusableProxy(name))
}

/// The environment names a proxy, in the variable given, that the HTTP
/// client can't use. As its middleware, it fails every request.
#[derive(Clone, Copy, Debug)]
struct UnusableProxy(&'static str);

impl std::fmt::Display for UnusableProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "VODscribe can't use the proxy set in {}, and doesn't connect without it. It has to look like \
             http://proxy.example:8080 or socks5://proxy.example:1080.",
            self.0
        )
    }
}

impl std::error::Error for UnusableProxy {}

impl ureq::middleware::Middleware for UnusableProxy {
    fn handle(
        &self,
        _: ureq::http::Request<ureq::SendBody>,
        _: ureq::middleware::MiddlewareNext,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        Err(ureq::Error::Other(Box::new(*self)))
    }
}

/// An HTTP client with `config`.
#[cfg(not(any(test, feature = "testkit")))]
pub(crate) fn client(config: ureq::config::Config) -> ureq::Agent {
    config.into()
}

/// An HTTP client with `config`; in a test build, a request that's the
/// test's is answered by the fake network (`testkit::net`), and any other
/// is refused, but to this computer or for a test that asks sites for real.
#[cfg(any(test, feature = "testkit"))]
pub(crate) fn client(config: ureq::config::Config) -> ureq::Agent {
    ureq::Agent::with_parts(config, crate::testkit::net::Connector::default(), crate::testkit::net::Resolver::default())
}

/// The error a canceled read returns. Not `ErrorKind::Interrupted`, which
/// `io::copy` and other readers retry rather than stop on.
fn canceled() -> io::Error {
    io::Error::other(crate::Canceled)
}

/// Wraps a reader, reporting bytes read and aborting when `cancel` is set.
pub(crate) struct ProgressReader<'a, R, F> {
    inner: R,
    read: u64,
    on_progress: F,
    cancel: &'a AtomicBool,
}

impl<'a, R: Read, F: FnMut(u64)> ProgressReader<'a, R, F> {
    pub(crate) fn new(inner: R, cancel: &'a AtomicBool, on_progress: F) -> Self {
        Self { inner, read: 0, on_progress, cancel }
    }
}

impl<R: Read, F: FnMut(u64)> Read for ProgressReader<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(canceled());
        }
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        (self.on_progress)(self.read);
        Ok(n)
    }
}

/// Fails unless `url` is an http(s) link to a host on the public internet
/// (see `public_url`, which links are fetched through).
pub fn check_public_url(url: &str) -> Result<()> {
    public_url(url).map(|_| ())
}

/// `url` if it's an http(s) link to a host on the public internet: not this
/// computer, the local network, or an address that resolves to them. Links
/// pasted in, and the image links sites give (thumbnails), are checked and
/// then fetched as this returns them, so a link can't make VODscribe (or
/// yt-dlp, for it) reach a router's page or the app's own media server. A
/// redirect isn't checked again. The host comes back as the plain ASCII name
/// it resolves as: a host written with look-alike characters
/// (`ⓛocalhost`, `127。0。0。1`) is checked, and then fetched, as what it
/// really names, so whatever fetches it next can't read it differently.
pub fn public_url(url: &str) -> Result<String> {
    let (scheme, rest) = url.split_once("://").ok_or(NotPublic("That isn't a link."))?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return Err(NotPublic("VODscribe only follows web links (https://…).").into());
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    // Characters other URL readers end the host at, or skip (Python's stops at
    // a backslash, while the resolver here reads past it): not a plain link.
    if authority.chars().any(|c| c == '\\' || c.is_whitespace() || c.is_control()) {
        return Err(NotPublic("That isn't a link.").into());
    }
    let (userinfo, host_port) = match authority.rsplit_once('@') {
        Some((user, h)) => (format!("{user}@"), h),
        None => (String::new(), authority),
    };
    let (raw_host, port) = match host_port.strip_prefix('[') {
        Some(v6) => match v6.split_once(']') {
            Some((ip, port)) => (ip, port),
            None => return Err(NotPublic("That isn't a link.").into()),
        },
        None => host_port.split_at(host_port.find(':').unwrap_or(host_port.len())),
    };
    let ipv6 = host_port.starts_with('[');
    // As the name resolves: Unicode folded to letters and digits (UTS #46),
    // then punycode, lowercase, without a trailing dot.
    let host = if ipv6 { raw_host.to_ascii_lowercase() } else { idna::domain_to_ascii(raw_host).unwrap_or_default() };
    let host = host.trim_end_matches('.').to_string();
    // Only a plain name (letters, digits, dots, hyphens, underscores) or an
    // IPv6 address, and a port of digits: nothing a later reader could split
    // differently.
    let plain = if ipv6 {
        host.parse::<std::net::Ipv6Addr>().is_ok()
    } else {
        host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    };
    let port_ok = port.is_empty()
        || port.strip_prefix(':').is_some_and(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    if !plain || !port_ok {
        return Err(NotPublic("That isn't a link.").into());
    }
    let local =
        || anyhow::Error::new(NotPublic("VODscribe doesn't follow links to this computer or the local network."));
    if host.is_empty() {
        return Err(NotPublic("That isn't a link.").into());
    }
    if host == "localhost"
        || [".localhost", ".local", ".internal", ".lan", ".home.arpa"].iter().any(|s| host.ends_with(s))
    {
        return Err(local());
    }
    let addresses: Vec<std::net::IpAddr> = match host.parse() {
        Ok(ip) => vec![ip],
        // A name: where it resolves now. (It could resolve elsewhere by the
        // time it's fetched; this keeps out the plain cases.)
        Err(_) => match lookup(&host) {
            Ok(found) => found,
            // A one-word name (a computer or router on the local network) isn't followed.
            Err(_) if !host.contains('.') => return Err(local()),
            // Otherwise it may resolve elsewhere: behind a proxy that resolves
            // names itself (set in the environment or the system's settings),
            // or once back online. The fetch reports it if it doesn't.
            Err(_) => Vec::new(),
        },
    };
    if addresses.iter().any(|ip| !is_public(*ip)) {
        return Err(local());
    }
    let host = if ipv6 { format!("[{host}]") } else { host };
    Ok(format!("{scheme}://{userinfo}{host}{port}{path}"))
}

/// The addresses `host` resolves to now. In a test build, those the test
/// says, if it says (`testkit::net`).
fn lookup(host: &str) -> io::Result<Vec<std::net::IpAddr>> {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(found) = crate::testkit::net::resolve(host) {
        return found;
    }
    std::net::ToSocketAddrs::to_socket_addrs(&(host, 443)).map(|found| found.map(|a| a.ip()).collect())
}

/// A link `public_url` won't follow, whatever happens later (not a web link,
/// or to this computer or the local network), as opposed to a lookup that
/// may work later.
#[derive(Debug)]
pub struct NotPublic(&'static str);

impl std::fmt::Display for NotPublic {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for NotPublic {}

/// Whether `e` is a link `public_url` won't ever follow.
pub fn is_not_public(e: &anyhow::Error) -> bool {
    e.downcast_ref::<NotPublic>().is_some()
}

fn is_public(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                // Carrier-grade NAT, 100.64.0.0/10. (Not the benchmarking
                // range, 198.18.0.0/15: proxy tools (Clash, sing-box, Surge)
                // answer every lookup with an address in it.)
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            // An IPv4 address carried in IPv6: IPv4-compatible (::a.b.c.d),
            // NAT64 (64:ff9b::/96) or 6to4 (2002:aabb:ccdd::/48).
            let carried = |hi: u16, lo: u16| std::net::Ipv4Addr::from(((hi as u32) << 16) | lo as u32);
            if seg[..6] == [0; 6] && !v6.is_loopback() && !v6.is_unspecified() || seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0]
            {
                return is_public(IpAddr::V4(carried(seg[6], seg[7])));
            }
            if seg[0] == 0x2002 && !is_public(IpAddr::V4(carried(seg[1], seg[2]))) {
                return false;
            }
            // Proxy tools' answers in IPv6, let through as their IPv4 ones are:
            // Mihomo's (fdfe:dcba:9876::/48) and older sing-box's (fc00::/18,
            // in the half of fc00::/7 no local network may take).
            if seg[..3] == [0xfdfe, 0xdcba, 0x9876] || seg[0] == 0xfc00 && seg[1] & 0xc000 == 0 {
                return true;
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                // Unique local (fc00::/7), link-local (fe80::/10) and the old site-local (fec0::/10).
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] & 0xffc0) == 0xfec0)
        }
    }
}

/// Opens a streaming GET request. Returns the body reader and its length, if
/// known. It fails when `cancel` is set (within `CANCEL_POLL`), before the
/// server answers or while reading, and reads fail when no data arrives for
/// `STALL_TIMEOUT`, rather than blocking on a dead connection.
pub fn get<'a>(url: &str, cancel: &'a AtomicBool) -> Result<(impl Read + 'a, Option<u64>)> {
    let body = get_from(url, 0, cancel)?;
    Ok((body.reader, body.len))
}

/// A body as `get_from` opens it.
pub struct Body<'a> {
    reader: GuardedReader<'a>,
    /// Its length, if known: from `from` on, if `ranged`.
    pub len: Option<u64>,
    /// The server sent part of the file (206): else the whole file, from
    /// its start.
    pub ranged: bool,
    /// Where that part starts in the file, as its `Content-Range` says.
    pub start: Option<u64>,
}

/// Where a `Content-Range` (`bytes <first>-<last>/<size>`) starts.
pub(crate) fn range_start(content_range: &str) -> Option<u64> {
    content_range.trim().strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}

impl Read for Body<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

/// `get`, asking for the file from byte `from` on (`Range: bytes=<from>-`)
/// when it isn't 0. A server that honours it answers with the rest
/// (`Body::ranged`); one that doesn't, with all of it.
pub fn get_from<'a>(url: &str, from: u64, cancel: &'a AtomicBool) -> Result<Body<'a>> {
    let range = (from > 0).then(|| format!("bytes={from}-"));
    // A test's recorded answer (`testkit::net`), read as a body is.
    #[cfg(any(test, feature = "testkit"))]
    {
        let headers: Vec<(String, String)> = range.iter().map(|r| ("Range".to_string(), r.clone())).collect();
        let asked = url.to_string();
        if let Some(answer) = unless_canceled(cancel, move || Ok(crate::testkit::net::answer(&asked, &headers)))? {
            let answer = answer.map_err(|e| failed(&format!("GET {}", redact(url)), e))?;
            let (len, ranged, start) = (Some(answer.body.len() as u64), answer.status == 206, answer.start);
            // Broken partway (`Net::breaks_partway`), it ends there with its error.
            let (at, end) = answer.breaks.map_or((usize::MAX, Ok(Vec::new())), |(at, kind)| (at, Err(kind.into())));
            let (tx, rx) = mpsc::sync_channel::<io::Result<Vec<u8>>>(2);
            // Held partway (`Net::holds_partway`), the rest comes once its
            // gate opens; from a thread of its own, as a slow site's would.
            std::thread::spawn(move || {
                let mut body = answer.body;
                body.truncate(at);
                if let Some((at, gate)) = answer.hold {
                    let rest = body.split_off(at.min(body.len()));
                    // None before it: asked for from there, as one carried on is.
                    if !body.is_empty() && tx.send(Ok(body)).is_err() {
                        return;
                    }
                    gate.wait();
                    body = rest;
                }
                // An empty chunk is the body's end.
                if body.is_empty() || tx.send(Ok(body)).is_ok() {
                    let _ = tx.send(end);
                }
            });
            let reader = GuardedReader { rx, pending: Vec::new(), offset: 0, eof: false, cancel };
            return Ok(Body { reader, len, ranged, start });
        }
    }
    let mut request = agent().get(url);
    if let Some(range) = &range {
        request = request.header("Range", range);
    }
    let asking = format!("GET {}", redact(url));
    // A site that takes its time to answer mustn't hold a stop.
    let resp = unless_canceled(cancel, move || request.call().map_err(|e| failed(&asking, e)))?;
    let ranged = resp.status().as_u16() == 206;
    let start = resp.headers().get("content-range").and_then(|v| v.to_str().ok()).and_then(range_start);
    let len = resp.body().content_length();
    let mut body = resp.into_body().into_reader();

    // ureq's reads block until data arrives, so read on a separate thread. If
    // the download is abandoned, the thread ends at its next read or when the
    // agent's overall body timeout expires.
    let (tx, rx) = mpsc::sync_channel::<io::Result<Vec<u8>>>(8);
    std::thread::spawn(move || {
        loop {
            let mut buf = vec![0u8; 1 << 16];
            let msg = match body.read(&mut buf) {
                Ok(n) => {
                    buf.truncate(n);
                    Ok(buf)
                }
                Err(e) => Err(e),
            };
            let done = !matches!(&msg, Ok(b) if !b.is_empty());
            if tx.send(msg).is_err() || done {
                return;
            }
        }
    });
    let reader = GuardedReader { rx, pending: Vec::new(), offset: 0, eof: false, cancel };
    Ok(Body { reader, len, ranged, start })
}

struct GuardedReader<'a> {
    rx: Receiver<io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    offset: usize,
    /// The reader thread exits after end of body; later reads must keep
    /// reporting end of body, not a closed channel.
    eof: bool,
    cancel: &'a AtomicBool,
}

impl Read for GuardedReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.offset == self.pending.len() {
            if self.eof {
                return Ok(0);
            }
            let waiting_since = Instant::now();
            loop {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(canceled());
                }
                match self.rx.recv_timeout(CANCEL_POLL) {
                    Ok(Ok(chunk)) if chunk.is_empty() => {
                        self.eof = true;
                        return Ok(0);
                    }
                    Ok(Ok(chunk)) => {
                        self.pending = chunk;
                        self.offset = 0;
                        break;
                    }
                    Ok(Err(e)) => return Err(e),
                    Err(RecvTimeoutError::Timeout) if waiting_since.elapsed() < STALL_TIMEOUT => {}
                    Err(RecvTimeoutError::Timeout) => {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "the download stalled"));
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the connection closed"));
                    }
                }
            }
        }
        let n = buf.len().min(self.pending.len() - self.offset);
        buf[..n].copy_from_slice(&self.pending[self.offset..self.offset + n]);
        self.offset += n;
        Ok(n)
    }
}

/// The body at `url`, which must be at most `max` bytes (for small files such
/// as playlists and checksum lists, read into memory).
pub fn get_bytes(url: &str, max: u64, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let (body, _) = get(url, cancel)?;
    let mut bytes = Vec::new();
    body.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        bail!("{} is larger than expected", redact(url));
    }
    Ok(bytes)
}

/// Lowercase hex, as SHA-256 sums are written.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads `body` into `out`, hashing each byte into `hasher`, after the
/// `len` bytes there are already, and at most `limit` more (None: to its
/// end); `on_progress` hears the bytes in all after each read. Returns
/// that count; on a failed read, what came is in `out` already.
fn copy_hashed(
    body: impl Read,
    out: &mut impl Write,
    hasher: &mut Sha256,
    mut len: u64,
    limit: Option<u64>,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(u64),
) -> io::Result<u64> {
    let mut reader = ProgressReader::new(body.take(limit.unwrap_or(u64::MAX)), cancel, |_| {});
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(len),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                out.flush()?;
                return Err(e);
            }
        };
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        len += n as u64;
        on_progress(len);
    }
}

/// Downloads `url` to `dest`, checking it against a pinned SHA-256 (and size,
/// when known). Nothing appears at `dest` unless it matches. `on_progress`
/// receives bytes so far. It isn't flushed to the disk: the program made of
/// it is (`deps::install_executable`).
pub fn download_verified(
    url: &str,
    dest: &Path,
    size: Option<u64>,
    sha256: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64),
) -> Result<()> {
    let part = dest.with_extension("part");
    let result = (|| -> Result<()> {
        let (body, _) = get(url, cancel)?;
        let mut out = crate::fresh::create_fresh(&part)?;
        let mut hasher = Sha256::new();
        // One byte past the size, to tell a longer file.
        let len = copy_hashed(body, &mut out, &mut hasher, 0, size.map(|s| s + 1), cancel, &mut on_progress)?;
        out.flush()?;
        let hash = hex(&hasher.finalize());
        if size.is_some_and(|size| len != size) || hash != sha256 {
            eprintln!("{}: got {len} bytes, sha256 {hash}", redact(url));
            return Err(Damaged.into());
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(fs::rename(&part, dest)?),
        Err(e) => {
            let _ = fs::remove_file(&part);
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::Canceled.into());
            }
            Err(e)
        }
    }
}

/// A download that arrived whole but didn't match its pinned size and
/// SHA-256.
#[derive(Debug)]
struct Damaged;

impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("A download was damaged or changed on the way, so VODscribe threw it away. Try again.")
    }
}

impl std::error::Error for Damaged {}

/// Where `download_resumable` keeps what it has of `dest`: beside it, its
/// whole name and `.part`.
pub fn part_of(dest: &Path) -> std::path::PathBuf {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    part.into()
}

/// Bytes of `dest`, a file of `size`, that `download_resumable` would carry
/// on from: what's at `dest`, or else in its part; none of a file longer
/// than it should be, or of a link, which it starts over. Not checked yet:
/// they're hashed when the download goes on.
pub(crate) fn had_of(dest: &Path, size: u64) -> u64 {
    let had = [dest.to_path_buf(), part_of(dest)].into_iter().find(|p| plain_file(p));
    let len = had.and_then(|p| fs::symlink_metadata(p).ok()).map_or(0, |m| m.len());
    if len > size { 0 } else { len }
}

/// Whether `path` is a plain file of its own: not a link (to a file
/// elsewhere), which a download would write through.
fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// The part file at `part`, for reading what it has and writing on: made
/// if it isn't there; anything there that isn't a plain file of its own (a
/// link) taken away first, never written through.
fn open_part(part: &Path) -> io::Result<File> {
    if fs::symlink_metadata(part).is_ok() && !plain_file(part) {
        fs::remove_file(part)?;
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    // And one made there meanwhile isn't followed either.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    options.open(part)
}

/// `download_verified`, carrying on from what an earlier try left
/// (`part_of(dest)`: a quit, a crash, the network gone): the bytes there are
/// hashed, the rest asked for from where they end (`get_from`), and hashed
/// as they come. A 206 whose `Content-Range` doesn't start there isn't
/// used: the whole file is asked for again. Reads stop at the file's size.
/// Its size and SHA-256 are checked over the whole file before it's renamed
/// to `dest`, so nothing at `dest` was ever unchecked. It's flushed to the
/// disk before too: renamed first, it could be there after a power cut at its
/// size but all zeros, and a file there is taken for whole. A `dest` already
/// there is checked again the same way, as if it were the part. A server
/// that sends the whole file again has it written from the start. A body
/// that ends before the file does keeps what came, for the next try to
/// carry on from; the file whole and not matching (junk a power cut left,
/// say) is deleted and downloaded once more from nothing, and then it
/// fails. Stopped or failed on the way, what it has stays, for the next
/// try. `on_progress` receives the bytes of the file it has so far.
pub fn download_resumable(
    url: &str,
    dest: &Path,
    size: u64,
    sha256: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64),
) -> Result<()> {
    let part = part_of(dest);
    if plain_file(dest) {
        fs::rename(dest, &part)?;
    }
    let had = fs::symlink_metadata(&part).map_or(0, |m| m.len());
    let mut result = resume(url, &part, size, sha256, cancel, &mut on_progress);
    if had > 0 && result.as_ref().is_err_and(|e| e.is::<Damaged>()) {
        let _ = fs::remove_file(&part);
        result = resume(url, &part, size, sha256, cancel, &mut on_progress);
    }
    match result {
        Ok(()) => {
            crate::db::flush_file(&part)?;
            Ok(fs::rename(&part, dest)?)
        }
        Err(e) if e.is::<Damaged>() => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
        Err(_) if cancel.load(Ordering::Relaxed) => Err(crate::Canceled.into()),
        Err(e) => Err(e),
    }
}

/// Whether `e` is the server refusing the range asked (416).
fn range_refused(e: &anyhow::Error) -> bool {
    matches!(cause(e), Some(ureq::Error::StatusCode(416)))
}

/// One try of `download_resumable`: what `part` has, then the rest.
fn resume(
    url: &str,
    part: &Path,
    size: u64,
    sha256: &str,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(u64),
) -> Result<()> {
    let mut out = open_part(part)?;
    // No more than the file's size: a longer one is junk, started over.
    if out.metadata()?.len() > size {
        out.set_len(0)?;
    }
    let mut hasher = Sha256::new();
    let mut len = copy_hashed(&mut out, &mut io::sink(), &mut hasher, 0, None, cancel, &mut |_| {})?;
    // What it had, if anything: nothing to tell before the first byte.
    if len > 0 {
        on_progress(len);
    }
    if len < size {
        let mut body = match get_from(url, len, cancel) {
            // The file there is shorter than what it has: what it has isn't of it.
            Err(e) if len > 0 && range_refused(&e) => return Err(Damaged.into()),
            body => body?,
        };
        let rest = body.ranged && body.start == Some(len);
        if len > 0 && !rest {
            // The whole file, written from its start: as sent, or asked
            // for again in place of a part that isn't the rest.
            if body.ranged {
                drop(body);
                body = get_from(url, 0, cancel)?;
            }
            out.set_len(0)?;
            hasher = Sha256::new();
            len = 0;
        }
        if body.ranged && body.start.is_some_and(|start| start != len) {
            return Err(Damaged.into());
        }
        io::Seek::seek(&mut out, io::SeekFrom::Start(len))?;
        len = copy_hashed(body, &mut out, &mut hasher, len, Some(size - len), cancel, on_progress)?;
        out.flush()?;
        if len < size {
            bail!("A download ended before it was whole. Try again: it carries on from where it stopped.");
        }
    }
    let hash = hex(&hasher.finalize());
    if hash != sha256 {
        eprintln!("{}: got {len} bytes, sha256 {hash}", redact(url));
        return Err(Damaged.into());
    }
    Ok(())
}

#[cfg(test)]
mod resume;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_links_are_followed() {
        for ok in ["https://www.twitch.tv/videos/1", "http://93.184.215.14/x", "https://[2606:4700::1111]/"] {
            assert!(check_public_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "https://localhost/x",
            "http://127.0.0.1:1234/media/1",
            "http://192.168.1.1/",
            "https://10.0.0.5/",
            "https://172.20.1.1/",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]:8080/",
            "http://[fd00::1]/",
            "http://[::ffff:192.168.0.1]/",
            "https://user@printer.local/",
            "http://100.100.1.1/",
            "http://0.0.0.0/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https:///nohost",
            // Look-alike characters, folded the way a resolver (and yt-dlp) folds them.
            "http://ⓛocalhost/x",
            "http://127。0。0。1/",
            "http://１２７.0.0.1/",
            // IPv4 carried in IPv6, and the old site-local range.
            "http://[::127.0.0.1]/",
            "http://[64:ff9b::c0a8:101]/",
            "http://[2002:7f00:1::]/",
            "http://[fec0::1]/",
            // A one-word name that doesn't resolve: a local computer.
            "http://intranet-host/",
            // A backslash, which Python's URL reading ends the host at (the
            // resolver here read past it to a public name).
            "http://127.0.0.1\\x.93.184.215.14.nip.io/Mediasite/Play/0123456789abcdef0123456789abcdef",
            "http://a b.com/",
            "http://example.com:80x/",
            "http://example.com:123456/",
            "http://[not-v6]/",
        ] {
            assert!(check_public_url(bad).is_err(), "{bad}");
        }
        // What's fetched is the name as it resolves.
        assert_eq!(public_url("https://WWW.Twitch.tv./videos/1?t=1").unwrap(), "https://www.twitch.tv/videos/1?t=1");
        assert_eq!(public_url("http://93.184.215.14:8080/x").unwrap(), "http://93.184.215.14:8080/x");
        assert_eq!(public_url("https://bücher.de/").unwrap(), "https://xn--bcher-kva.de/", "a real name in Unicode");
        // Proxy tools' fake addresses are followed: the proxy fetches the real site.
        for fake in ["198.18.0.7", "[fdfe:dcba:9876::7]", "[fc00::7]", "[fc00:3fff::7]", "[2001:2::7]"] {
            assert!(check_public_url(&format!("http://{fake}/")).is_ok(), "{fake}");
        }
        for local in ["[fc00:4000::7]", "[fdfe:dcba:9877::7]"] {
            assert!(check_public_url(&format!("http://{local}/")).is_err(), "{local}");
        }
        assert!(is_not_public(&check_public_url("http://192.168.1.1/").unwrap_err()));
        // A dotted name that doesn't resolve here may elsewhere (a proxy, later).
        assert!(check_public_url("https://does-not-exist.invalid/").is_ok());
        assert_eq!(public_url("https://u@example.com:8443?a").unwrap(), "https://u@example.com:8443?a");
        assert_eq!(public_url("http://[2606:4700::1111]:8080/x").unwrap(), "http://[2606:4700::1111]:8080/x");
    }

    use std::net::TcpListener;
    use std::sync::Arc;

    /// Serves one response: `body`, then stays connected without sending more
    /// if `stall` is set (claiming more bytes than it sends).
    fn serve(body: &'static [u8], stall: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = conn.read(&mut req);
            let len = if stall { body.len() + 1000 } else { body.len() };
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n\r\n").unwrap();
            conn.write_all(body).unwrap();
            conn.flush().unwrap();
            if stall {
                std::thread::sleep(Duration::from_secs(30));
            }
        });
        format!("http://{addr}/file")
    }

    #[test]
    fn verified_downloads_keep_only_matching_files() {
        let never = AtomicBool::new(false);
        let dir = crate::TempDir::new("verify");
        let dest = dir.join("file");
        let good = hex(&Sha256::digest(b"hello world"));
        let bad = hex(&Sha256::digest(b"something else"));
        assert!(download_verified(&serve(b"hello world", false), &dest, Some(11), &bad, &never, |_| {}).is_err());
        assert!(download_verified(&serve(b"hello world", false), &dest, Some(5), &good, &never, |_| {}).is_err());
        assert!(!dest.exists() && !dest.with_extension("part").exists(), "a mismatch leaves nothing behind");
        download_verified(&serve(b"hello world", false), &dest, Some(11), &good, &never, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"hello world");
    }

    /// A request that fails for the connection or the server says so as a
    /// pasted link that fails does (`plainly`), not in the HTTP client's
    /// words, and is still told from one refused (`refused_with`).
    #[test]
    fn a_request_that_fails_says_why_in_plain_words() {
        let get = |url: &str| get_bytes(url, 100, &AtomicBool::new(false)).unwrap_err();
        let as_yt_dlp = |error: &str| crate::fetch::clean_error(&format!("ERROR: [site] id: {error}"));
        // Nothing listens there, nor can another spec's host.
        let offline = format!("{:#}", get("http://127.0.0.1:9/x"));
        assert_eq!(offline, "Couldn't connect. Check your internet connection and try again.");
        assert_eq!(offline, as_yt_dlp("[Errno 111] Connection refused"));
        let net = crate::testkit::Net::new();
        for status in [429, 503] {
            let url = format!("https://net-words.example/{status}");
            net.answers(&url, status);
            let e = get(&url);
            assert_eq!(format!("{e:#}"), as_yt_dlp(&format!("HTTP Error {status}: No")));
            assert_eq!(refused_with(&e), Some(status));
        }
        net.answers("https://net-words.example/404", 404);
        let e = get("https://net-words.example/404?token=x");
        assert_eq!(format!("{e:#}"), "GET https://net-words.example/404: http status: 404");
        assert!(is_client_error(&e));
        let untrusted = io::Error::new(io::ErrorKind::InvalidData, "invalid peer certificate: UnknownIssuer");
        let e = failed("GET https://net-words.example/", untrusted.into());
        assert!(e.to_string().starts_with("Something else answered in the site's place"), "{e:#}");
        let said = "[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: unable to get local issuer certificate";
        assert_eq!(e.to_string(), as_yt_dlp(said));
    }

    /// The environment's one variable `name`, set to `proxy`.
    fn set(name: &'static str, proxy: &'static str) -> impl Fn(&str) -> Option<OsString> {
        move |asked| (asked == name).then(|| proxy.into())
    }

    /// A proxy that can't be used is said so, and nothing goes past it
    /// (`config`: "One that can't be used fails them all").
    #[test]
    fn a_proxy_that_cant_be_used_is_never_gone_past() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let link = format!("http://{}/", listener.local_addr().unwrap());
        let client = client(config(set("HTTPS_PROXY", "quic://proxy.example:8080")).build());
        let e = failed("GET it", client.get(&link).call().unwrap_err());
        assert!(e.to_string().starts_with("VODscribe can't use the proxy set in HTTPS_PROXY, and"), "{e:#}");
        listener.set_nonblocking(true).unwrap();
        assert_eq!(listener.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock, "connected directly");
        for usable in ["http://user:pass@proxy.example:8080", "proxy.example:8080", "socks5h://127.0.0.1:1080", ""] {
            assert!(unusable_proxy(set("all_proxy", usable)).is_none(), "{usable}");
        }
        // The first that's set is the one that counts.
        let both = |name: &str| set("ALL_PROXY", "no proxy")(name).or(set("http_proxy", "http://proxy.example")(name));
        assert_eq!(unusable_proxy(both).map(|proxy| proxy.0), Some("ALL_PROXY"));
        assert!(unusable_proxy(|_| None).is_none());
    }

    /// Requests go through a SOCKS proxy, which used to be left out
    /// (`config`: "an HTTP or a SOCKS one").
    #[test]
    fn requests_go_through_a_socks_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = ureq::Proxy::new(&format!("socks5://{}", listener.local_addr().unwrap())).unwrap();
        let asked = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            // Its version and one way to log in: none.
            conn.read_exact(&mut [0u8; 3]).unwrap();
            conn.write_all(&[5, 0]).unwrap();
            // "Connect to", an IPv4 address and its port.
            let mut connect = [0u8; 10];
            conn.read_exact(&mut connect).unwrap();
            conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let _ = conn.read(&mut [0u8; 1024]);
            conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello").unwrap();
            connect
        });
        let client = client(config(|_| None).proxy(Some(proxy)).build());
        // Nothing listens there: only the proxy answers.
        let mut answer = client.get("http://127.0.0.1:9/").call().unwrap();
        assert_eq!(answer.body_mut().read_to_string().unwrap(), "hello");
        assert_eq!(asked.join().unwrap(), [5, 1, 0, 1, 127, 0, 0, 1, 0, 9]);
    }

    #[test]
    fn small_bodies_have_a_limit() {
        let never = AtomicBool::new(false);
        assert_eq!(get_bytes(&serve(b"hello", false), 5, &never).unwrap(), b"hello");
        assert!(get_bytes(&serve(b"hello world", false), 5, &never).is_err());
    }

    #[test]
    fn reads_a_whole_body() {
        let never = AtomicBool::new(false);
        let (mut body, len) = get(&serve(b"hello world", false), &never).unwrap();
        let mut out = Vec::new();
        body.read_to_end(&mut out).unwrap();
        assert_eq!((out.as_slice(), len), (&b"hello world"[..], Some(11)));
        assert_eq!(body.read(&mut [0u8; 8]).unwrap(), 0, "end of body repeats");
    }

    /// A download stopped while its server hasn't answered yet ends then
    /// (`get`: "It fails when `cancel` is set …, before the server answers").
    #[test]
    fn cancel_ends_a_download_the_server_has_not_answered() {
        let (net, asked) = (crate::testkit::Net::new(), crate::testkit::Gate::new());
        net.serves("https://net-unanswered.example/", "late").holds("https://net-unanswered.example/", &asked);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let getting = std::thread::spawn(move || get_bytes("https://net-unanswered.example/x", 100, &flag));
        asked.reached();
        cancel.store(true, Ordering::Relaxed);
        crate::testkit::eventually("the download ends, the server still quiet", || getting.is_finished());
        assert!(crate::is_canceled(&getting.join().unwrap().unwrap_err()));
    }

    #[test]
    fn cancel_ends_a_stalled_download_promptly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (body, _) = get(&serve(b"partial", true), &cancel).unwrap();
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        // io::copy retries ErrorKind::Interrupted, so this also checks that
        // cancellation isn't reported that way.
        let mut reader = ProgressReader::new(body, &cancel, |_| {});
        let err = io::copy(&mut reader, &mut io::sink()).unwrap_err();
        assert_eq!(err.to_string(), "canceled");
        assert!(crate::is_canceled(&err.into()));
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
    }
}
