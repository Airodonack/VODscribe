//! The local servers' shared specs (loopback.rs): the port held on both
//! loopback addresses, the requests answered and refused, and the bounds
//! on what another program on the computer can make the app do.

use super::*;

fn request(method: &str, host: Option<&str>) -> Request {
    let headers = host.map(|h| ("Host".to_string(), h.to_string())).into_iter().collect();
    Request { method: method.into(), url: "/".into(), headers, body: Vec::new() }
}

/// A server on 127.0.0.1 answering every request with `answer`,
/// `max_active` at once, taking bodies of `max_body` bytes at most; its
/// address.
fn server(
    name: &'static str,
    max_active: usize,
    max_body: u64,
    answer: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> std::net::SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener.incoming(), name, max_active, max_body, None, Arc::new(answer)));
    addr
}

/// `request` sent on a new connection to `addr`.
fn ask(addr: std::net::SocketAddr, request: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    stream
}

/// What `stream` is answered within two seconds (well inside the read
/// timeout a server waiting on the request would take), to the
/// connection's end.
fn answer_to(mut stream: &TcpStream) -> String {
    // (macOS refuses it on a connection the server has closed already with the
    // request unread, as `refuse` does: there's nothing to wait for then.)
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

/// Threads of this process named `name`, where that can be counted.
fn threads_named(name: &str) -> Option<usize> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    let named = |t: &std::fs::DirEntry| std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == name);
    Some(tasks.flatten().filter(named).count())
}

/// The port is held on 127.0.0.1 and, where there's IPv6, on ::1 (loopback.rs
/// `bind_both`: "Webviews resolve `localhost` to either (often ::1 first),
/// so the app holds both: otherwise another account on the computer could
/// listen on the other one and get the app's commands").
#[test]
fn holds_one_port_on_both_loopbacks() {
    let (listeners, port) = bind_both().unwrap();
    let addrs: Vec<_> = listeners.iter().map(|l| l.local_addr().unwrap()).collect();
    assert!(addrs.iter().all(|a| a.port() == port && a.ip().is_loopback()));
    assert!(addrs.iter().any(|a| a.is_ipv4()));
    // Where there's IPv6, ::1 is held too, so nothing else can answer `localhost` there.
    if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok() {
        assert!(addrs.iter().any(|a| a.is_ipv6()), "{addrs:?}");
    }
}

/// A port of which another account on the computer has the IPv6 side is left
/// for the next one, also where Windows says "access denied" for it and not
/// "in use", as it does when that account listens on every address
/// (loopback.rs `bind_both`: "otherwise another account on the computer
/// could listen on the other one and get the app's commands").
#[cfg(windows)]
#[test]
fn leaves_a_port_another_account_listens_on() {
    let first = std::cell::Cell::new(true);
    let (listeners, _) = bind_with(|port| match first.replace(false) {
        // WSAEACCES
        true => Err(std::io::Error::from_raw_os_error(10013)),
        false => TcpListener::bind((Ipv6Addr::LOCALHOST, port)),
    })
    .unwrap();
    assert!(!first.get() && listeners.len() == 2, "127.0.0.1 alone: {listeners:?}");
}

/// Only a GET or HEAD naming exactly the server's own host is answered
/// (loopback.rs `check`: "it must be a GET or HEAD (else 405), naming
/// exactly this server's `host` (else 403), so a page that reaches the
/// server through DNS rebinding, with its own name in the Host header, gets
/// nothing").
#[test]
fn answers_only_its_own_host_and_reads() {
    let host = "localhost:41723";
    assert_eq!(check(&request("GET", Some(host)), host), Ok(()));
    assert_eq!(check(&request("HEAD", Some(host)), host), Ok(()));
    assert_eq!(check(&request("POST", Some(host)), host), Err(405));
    assert_eq!(check(&request("GET", Some("evil.example:41723")), host), Err(403), "DNS rebinding");
    assert_eq!(check(&request("GET", Some("127.0.0.1:41723")), host), Err(403), "another name for it");
    assert_eq!(check(&request("GET", Some("localhost:41724")), host), Err(403));
    assert_eq!(check(&request("GET", None), host), Err(403));
}

/// Each answer says its body's length and closes the connection after it;
/// a HEAD's has no body (loopback.rs `serve`: "one request per connection
/// … Always sends the body's length (players need it to seek and to show a
/// timeline) and closes the connection after").
#[test]
fn each_answer_says_its_length_and_closes_the_connection() {
    let addr = server("lb-answer", 4, 0, |_| Response::bytes(200, b"x".to_vec()));
    let text = answer_to(&ask(addr, &format!("GET /a.js HTTP/1.1\r\nHost: {addr}\r\n\r\n")));
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
    assert!(text.contains("Content-Length: 1\r\n") && text.contains("Connection: close\r\n"), "{text}");
    // The connection ended once the answer was sent: all of it was read.
    assert!(text.ends_with("\r\n\r\nx"), "{text}");
    let head = answer_to(&ask(addr, &format!("HEAD /a.js HTTP/1.1\r\nHost: {addr}\r\n\r\n")));
    assert!(head.starts_with("HTTP/1.1 200 OK") && head.contains("Content-Length: 1\r\n"), "{head}");
    assert!(head.ends_with("\r\n\r\n"), "a HEAD's answer has no body: {head}");
}

/// Past its limit of connections at once, each one more is refused with
/// 503 at once, without a thread or a wait for its request (loopback.rs
/// `serve`: "past `max_active` connections at once, with 503"; "Refused
/// here, without a thread or a wait for its request: another program on
/// the computer opening connections by the thousand would otherwise get a
/// thread in the app for each"). The connections are taken in the order
/// they were made, so the two held come first.
#[test]
fn past_its_limit_refuses_at_once_without_a_thread_each() {
    let addr = server("lb-busy", 2, 0, |_| Response::empty(200));
    // Another program opening connections and sending nothing.
    let held: Vec<_> = (0..2).map(|_| TcpStream::connect(addr).unwrap()).collect();
    let more: Vec<_> = (0..50).map(|_| TcpStream::connect(addr).unwrap()).collect();
    for stream in &more {
        let text = answer_to(stream);
        assert!(text.starts_with("HTTP/1.1 503"), "{text:?}");
    }
    if let Some(n) = threads_named("lb-busy") {
        assert!(n <= 2, "{n} threads for 2 connections served and 50 refused");
    }
    drop(held);
}

/// A body sent to a server that takes none is refused before it's read
/// (loopback.rs `serve`: "A request's body may be at most `max_body` bytes
/// (else 413)"): a web page or program sending a large body isn't waited
/// for and kept in memory.
#[test]
fn a_body_where_none_is_taken_is_refused_unread() {
    let addr = server("lb-body", 4, 0, |_| Response::empty(200));
    let mut stream = TcpStream::connect(addr).unwrap();
    let host = format!("Host: {addr}");
    stream.write_all(format!("POST / HTTP/1.1\r\n{host}\r\nContent-Length: 16000000\r\n\r\n").as_bytes()).unwrap();
    let text = answer_to(&stream);
    assert!(text.starts_with("HTTP/1.1 413"), "{text:?}");
}

/// A body up to the server's limit is read and given to its answer; one
/// byte more is refused (loopback.rs `serve`: "A request's body may be at
/// most `max_body` bytes (else 413)").
#[test]
fn a_body_up_to_the_limit_is_read_and_one_past_it_refused() {
    let addr = server("lb-limit", 4, 16, |request| Response::bytes(200, request.body.clone()));
    let post = |body: &str| {
        let request = format!("POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        answer_to(&ask(addr, &request))
    };
    let whole = post("sixteen bytes ok");
    assert!(whole.starts_with("HTTP/1.1 200") && whole.ends_with("\r\n\r\nsixteen bytes ok"), "{whole:?}");
    let over = post("seventeen bytes!!");
    assert!(over.starts_with("HTTP/1.1 413"), "{over:?}");
}

/// A request's head is read whole up to 64 KiB, its last header too
/// (loopback.rs `MAX_HEAD`: "The most a request's head (its line and
/// headers) may take").
#[test]
fn a_request_head_up_to_its_most_is_read_whole() {
    let addr = server("lb-head", 4, 0, |request| Response::bytes(200, request.header("Host").unwrap_or("").into()));
    let padding = "a".repeat(60 * 1024);
    let text = answer_to(&ask(addr, &format!("GET / HTTP/1.1\r\nX-Padding: {padding}\r\nHost: localhost\r\n\r\n")));
    assert!(text.ends_with("\r\n\r\nlocalhost"), "{}", &text[..text.len().min(200)]);
}

/// A server of one connection at a time, its limits those of `limits`, that
/// answers with `size` bytes; its address.
fn limited(name: &'static str, limits: Limits, size: usize) -> std::net::SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let answer = move |_: &Request| Response::bytes(200, vec![b'x'; size]);
    std::thread::spawn(move || serve_each(listener.incoming(), name, 1, limits, Arc::new(answer)));
    addr
}

/// Whether the server at `addr`, busy with the one connection it takes,
/// takes another within ten seconds.
fn freed(addr: std::net::SocketAddr) -> bool {
    let over = Instant::now() + Duration::from_secs(10);
    while Instant::now() < over {
        let text = answer_to(&ask(addr, &format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n")));
        if text.starts_with("HTTP/1.1 200") {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// A program that sends its request a byte at a time holds a connection no
/// longer than one that sends nothing (loopback.rs `serve`: "its head is
/// waited for only so long ... Another program could otherwise hold every
/// connection there is, by a byte now and then or by never reading").
#[test]
fn a_request_sent_a_byte_at_a_time_is_given_up_on() {
    let limits = Limits { max_body: 0, head_within: Duration::from_millis(500), taken_within: None };
    let addr = limited("lb-drip", limits, 0);
    let mut dripping = TcpStream::connect(addr).unwrap();
    // (Till the server lets go of it: a write to it fails then.)
    let drip = std::thread::spawn(move || {
        while dripping.write_all(b"G").is_ok() {
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    std::thread::sleep(Duration::from_millis(100));
    assert!(freed(addr), "the connection was held by a byte now and then");
    drip.join().unwrap();
}

/// A program that asks for an answer and never reads it is given up on, where
/// the server has a limit for that (loopback.rs `serve`: "an answer not taken
/// within `taken_within`, if there is such a limit, is given up on").
#[test]
fn an_answer_never_read_is_given_up_on() {
    let limits =
        Limits { max_body: 0, head_within: Duration::from_secs(10), taken_within: Some(Duration::from_millis(500)) };
    // More than the system keeps for a connection nobody reads.
    let addr = limited("lb-unread", limits, 64 << 20);
    let unread = ask(addr, &format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n"));
    std::thread::sleep(Duration::from_millis(100));
    let over = Instant::now() + Duration::from_secs(10);
    let busy = || {
        let text = answer_to(&ask(addr, &format!("HEAD / HTTP/1.1\r\nHost: {addr}\r\n\r\n")));
        !text.starts_with("HTTP/1.1 200")
    };
    assert!(busy(), "it was all taken unread");
    while busy() {
        assert!(Instant::now() < over, "the connection was held by an answer nobody reads");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(unread);
}

/// With no connection to be had (no file handle left) the server waits
/// between its tries (loopback.rs `serve_each`: "a whole processor's work
/// otherwise"), and takes the next that comes.
#[test]
fn a_connection_that_cant_be_taken_is_waited_on() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let failing = (0..5).map(|_| Err(std::io::Error::other("no file handle left")));
    let limits = Limits { max_body: 0, head_within: HEAD_WITHIN, taken_within: None };
    let from = Instant::now();
    std::thread::spawn(move || {
        let incoming = failing.chain(std::iter::once_with(move || listener.accept().map(|(stream, _)| stream)));
        serve_each(incoming, "lb-failing", 1, limits, Arc::new(|_: &Request| Response::empty(200)));
    });
    let text = answer_to(&ask(addr, &format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n")));
    assert!(text.starts_with("HTTP/1.1 200"), "{text:?}");
    assert!(from.elapsed() >= 5 * FAILED_WAIT, "tried again at once, {:?}", from.elapsed());
}
