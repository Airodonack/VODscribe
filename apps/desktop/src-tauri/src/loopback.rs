//! What the app's local HTTP servers share: the app server (app_server.rs,
//! the app's pages), the media server (media.rs, local video files) and the
//! tests' hook (e2e.rs). All answer only on this computer's loopback
//! addresses, through [`serve`].

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

/// One free port on both 127.0.0.1 and [::1]. Webviews resolve `localhost` to
/// either (often ::1 first), so the app holds both: otherwise another account
/// on the computer could listen on the other one and get the app's commands.
// Only release builds serve the app over HTTP (app_server.rs).
#[cfg_attr(dev, allow(dead_code))]
pub(crate) fn bind_both() -> Result<(Vec<TcpListener>, u16)> {
    bind_with(|port| TcpListener::bind((Ipv6Addr::LOCALHOST, port)))
}

/// `bind_both`, with `v6` to listen at a port of ::1.
fn bind_with(v6: impl Fn(u16) -> std::io::Result<TcpListener>) -> Result<(Vec<TcpListener>, u16)> {
    for _ in 0..20 {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = v4.local_addr()?.port();
        match v6(port) {
            Ok(v6) => return Ok((vec![v4, v6], port)),
            // Taken on ::1, perhaps on purpose: try another port.
            Err(e) if e.kind() == ErrorKind::AddrInUse => continue,
            // How Windows says it where another account listens on every address.
            Err(e) if cfg!(windows) && e.kind() == ErrorKind::PermissionDenied => continue,
            // No IPv6 here, so `localhost` can only mean 127.0.0.1.
            Err(_) => return Ok((vec![v4], port)),
        }
    }
    bail!("no free loopback port")
}

/// Whether to answer `request`, or the status to refuse it with: it must be a
/// GET or HEAD (else 405), naming exactly this server's `host` (else 403), so
/// a page that reaches the server through DNS rebinding, with its own name in
/// the Host header, gets nothing.
pub(crate) fn check(request: &Request, host: &str) -> Result<(), u16> {
    if !matches!(request.method.as_str(), "GET" | "HEAD") {
        return Err(405);
    }
    if !request.headers("Host").any(|h| h == host) {
        return Err(403);
    }
    Ok(())
}

/// A request as read: its method, URL (path and query, as sent), headers and body.
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) url: String,
    headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Request {
    /// The values of the headers called `name` (in any case).
    pub(crate) fn headers<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// The value of the first header called `name`.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// An answer: a status, headers, and a body of a known length.
pub(crate) struct Response {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Box<dyn Read + Send>,
    len: u64,
    then: Option<Box<dyn FnOnce() + Send>>,
}

impl Response {
    /// `status` with no body.
    pub(crate) fn empty(status: u16) -> Self {
        Self::bytes(status, Vec::new())
    }

    pub(crate) fn bytes(status: u16, body: Vec<u8>) -> Self {
        let len = body.len() as u64;
        Self::reader(status, Box::new(std::io::Cursor::new(body)), len)
    }

    /// `len` bytes read from `body` (a file streams as it's sent).
    pub(crate) fn reader(status: u16, body: Box<dyn Read + Send>, len: u64) -> Self {
        Self { status, headers: Vec::new(), body, len, then: None }
    }

    pub(crate) fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// Runs `then` once the answer is sent.
    // Only the tests' builds use it (their request log, e2e.rs's quit).
    #[cfg_attr(not(feature = "e2e"), allow(dead_code))]
    pub(crate) fn then(mut self, then: impl FnOnce() + Send + 'static) -> Self {
        self.then = Some(Box::new(then));
        self
    }
}

/// What a server answers a request with.
pub(crate) type Answer = dyn Fn(&Request) -> Response + Send + Sync;

/// Answers each connection of `incoming` on a thread of its own, one request
/// per connection, with `answer`; past `max_active` connections at once, with
/// 503. Always sends the body's length (players need it to seek and to show a
/// timeline) and closes the connection after. A request's body may be at most
/// `max_body` bytes (else 413), and its head is waited for only so long
/// (`HEAD_WITHIN`); an answer not taken within `taken_within`, if there is
/// such a limit, is given up on. Another program could otherwise hold every
/// connection there is, by a byte now and then or by never reading.
///
/// This was tiny_http, and the page then sometimes stayed empty for two
/// minutes at start (WebKitGTK and macOS's WebKit, mostly in the tests): its
/// thread pool can count a thread as free that it has already woken for an
/// earlier connection, and then leaves the new connection waiting until a
/// thread comes back, which a kept-alive connection only does when the web
/// view drops it, about two minutes later. The start's burst of script
/// preloads hit that, one preload never got its answer, and the page waited
/// on it. (tiny_http also drops a `Connection: close` set on a response.)
pub(crate) fn serve(
    incoming: impl Iterator<Item = std::io::Result<TcpStream>>,
    name: &str,
    max_active: usize,
    max_body: u64,
    taken_within: Option<Duration>,
    answer: Arc<Answer>,
) {
    let limits = Limits { max_body, head_within: HEAD_WITHIN, taken_within };
    serve_each(incoming, name, max_active, limits, answer);
}

/// What one connection may take.
#[derive(Clone, Copy)]
struct Limits {
    max_body: u64,
    head_within: Duration,
    taken_within: Option<Duration>,
}

/// `serve`, for each of the connections `incoming`.
fn serve_each(
    incoming: impl Iterator<Item = std::io::Result<TcpStream>>,
    name: &str,
    max_active: usize,
    limits: Limits,
    answer: Arc<Answer>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in incoming {
        let Ok(stream) = stream else {
            // With no file handle left it fails at once, again and again,
            // till one is closed: a whole processor's work otherwise.
            std::thread::sleep(FAILED_WAIT);
            continue;
        };
        // Refused here, without a thread or a wait for its request: another
        // program on the computer opening connections by the thousand would
        // otherwise get a thread in the app for each.
        if active.load(Ordering::SeqCst) >= max_active {
            refuse(stream);
            continue;
        }
        // Only this loop adds, so the count checked is the count added to.
        active.fetch_add(1, Ordering::SeqCst);
        let (answer, done) = (answer.clone(), active.clone());
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            let _ = handle(stream, limits, &*answer);
            done.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Answers `stream` 503 without reading its request.
fn refuse(mut stream: TcpStream) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.shutdown(Shutdown::Write);
}

/// The most a request's head (its line and headers) may take.
const MAX_HEAD: u64 = 64 * 1024;
/// The most a body may take where one is taken at all (the tests' hook).
#[cfg_attr(not(feature = "e2e"), allow(dead_code))]
pub(crate) const MAX_BODY: u64 = 16 * 1024 * 1024;

/// How long a request's head is waited for, all of it. (It was so long for
/// each read: one byte every few seconds held a thread for days.)
const HEAD_WITHIN: Duration = Duration::from_secs(10);
/// The wait after a connection that couldn't be taken.
const FAILED_WAIT: Duration = Duration::from_millis(50);

/// `stream`, read and written till `by` at most, if it's set: each read and
/// write waits only for the time left.
struct Timed<'a> {
    stream: &'a TcpStream,
    by: Option<Instant>,
}

impl Timed<'_> {
    /// The time left, None if there's no limit; an error once it's up.
    fn left(&self) -> std::io::Result<Option<Duration>> {
        let Some(by) = self.by else { return Ok(None) };
        match by.saturating_duration_since(Instant::now()) {
            Duration::ZERO => Err(ErrorKind::TimedOut.into()),
            left => Ok(Some(left)),
        }
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(left) = self.left()? {
            self.stream.set_read_timeout(Some(left))?;
        }
        self.stream.read(buf)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(left) = self.left()? {
            self.stream.set_write_timeout(Some(left))?;
        }
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// Reads one request from `stream`, answers it and closes the connection.
fn handle(stream: TcpStream, limits: Limits, answer: &Answer) -> std::io::Result<()> {
    let within = |time: Duration| Some(Instant::now() + time);
    let mut reader = BufReader::new(Timed { stream: &stream, by: within(limits.head_within) });
    let mut head = (&mut reader).take(MAX_HEAD);
    let mut first = String::new();
    head.read_line(&mut first)?;
    let mut words = first.split_whitespace();
    let (method, url) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("/").to_string());
    let (mut line, mut headers) = (String::new(), Vec::new());
    loop {
        line.clear();
        if head.read_line(&mut line)? == 0 || line.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let mut request = Request { method, url, headers, body: Vec::new() };
    let len = request.header("Content-Length").and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
    let response = if len > limits.max_body {
        Response::empty(413)
    } else {
        // (The body, only ever the tests' hook's, has as long again.)
        reader.get_mut().by = within(limits.head_within);
        (&mut reader).take(len).read_to_end(&mut request.body)?;
        answer(&request)
    };
    write(&mut Timed { stream: &stream, by: limits.taken_within.and_then(within) }, &request, response)
}

fn write(stream: &mut impl Write, request: &Request, mut response: Response) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, reason(response.status));
    for (name, value) in &response.headers {
        head += &format!("{name}: {value}\r\n");
    }
    head += &format!("Content-Length: {}\r\nConnection: close\r\n\r\n", response.len);
    stream.write_all(head.as_bytes())?;
    if request.method != "HEAD" {
        std::io::copy(&mut (&mut response.body).take(response.len), stream)?;
    }
    stream.flush()?;
    if let Some(then) = response.then.take() {
        then();
    }
    Ok(())
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

#[cfg(test)]
mod tests;
