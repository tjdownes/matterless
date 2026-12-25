// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The live connection through a web proxy, by the same settings as the REST calls (`ureq::Proxy`: the environment variables and
//! `NO_PROXY`): HTTP `CONNECT`, over TLS first for an `https://` proxy, then the usual verified TLS to the server inside the tunnel.
//! The proxy only ever sees the server's name and port and its own credentials; the sign-in token travels inside that TLS.

use base64::{Engine, prelude::BASE64_STANDARD};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use ureq::{Proxy, ProxyProtocol};

/// What the WebSocket runs over: the socket itself, or TLS to the proxy around it.
pub trait Duplex: Read + Write {}
impl<T: Read + Write> Duplex for T {}

/// The one socket of a connection, read here while others hold it to change its timeouts or close it. Shared, never `try_clone`d: on
/// Windows a timeout set on one copy may not reach the other.
struct Shared(Arc<TcpStream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

/// The most a proxy may answer before its blank line.
const REPLY_MAX: usize = 8 << 10;
// shortcut: the 30 s is per read, so a TLS handshake trickled byte by byte (proxy or server) has no overall deadline; it only holds up
// the WebSocket thread. Add a deadline around the socket if that ever matters.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The proxy to use for `url`, as ureq would choose for a request to it. Never for plain `ws://` (localhost only): the token would
/// cross the proxy in the clear. SOCKS is not built into ureq here either.
pub fn for_url<'a>(url: &str, proxy: Option<&'a Proxy>) -> Option<&'a Proxy> {
    let uri: ureq::http::Uri = url.parse().ok()?;
    proxy.filter(|p| uri.scheme_str() == Some("wss") && matches!(p.protocol(), ProxyProtocol::Http | ProxyProtocol::Https) && !p.is_no_proxy(&uri))
}

/// How long the address lookup may take, and how many may run at once, those given up on included. Every server has a connection
/// (`servers_live`) and they all start together, so this leaves room for a dozen servers beside a few stuck lookups.
const LOOKUP: Duration = Duration::from_secs(10);
const LOOKUPS_MAX: usize = 16;

/// std has no timeout for a DNS lookup, so it runs on a thread of its own, which is left behind when it takes longer than `wait`.
fn within<T: Send + 'static>(wait: Duration, lookup: impl FnOnce() -> io::Result<T> + Send + 'static) -> io::Result<T> {
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    let slow = || io::Error::new(io::ErrorKind::TimedOut, "looking up the address took too long");
    if RUNNING.fetch_add(1, Ordering::Relaxed) >= LOOKUPS_MAX {
        RUNNING.fetch_sub(1, Ordering::Relaxed);
        return Err(slow());
    }
    let (tx, rx) = mpsc::channel();
    let started = std::thread::Builder::new().spawn(move || {
        let found = lookup();
        RUNNING.fetch_sub(1, Ordering::Relaxed); // before the answer is read, so the next lookup sees the free slot
        let _ = tx.send(found);
    });
    if let Err(e) = started {
        RUNNING.fetch_sub(1, Ordering::Relaxed);
        return Err(e);
    }
    rx.recv_timeout(wait).map_err(|_| slow())?
}

/// TCP connect to each resolved address in turn, then 30 s read and write timeouts.
fn tcp(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::other("could not resolve the address");
    let name = host.trim_matches(['[', ']']).to_string();
    let found: Vec<SocketAddr> = within(LOOKUP, move || Ok((name.as_str(), port).to_socket_addrs()?.collect()))?;
    for addr in found {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(s) => {
                s.set_read_timeout(Some(TIMEOUT))?;
                s.set_write_timeout(Some(TIMEOUT))?;
                return Ok(s);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// A stream that reaches `host:port`, and its socket (to change the timeouts later, or close it). `tls` is for an `https://` proxy.
pub fn open(host: &str, port: u16, proxy: Option<&Proxy>, tls: impl FnOnce() -> crate::api::R<Arc<rustls::ClientConfig>>) -> crate::api::R<(Box<dyn Duplex>, Arc<TcpStream>)> {
    let Some(p) = proxy else {
        let s = Arc::new(tcp(host, port)?);
        return Ok((Box::new(Shared(s.clone())), s));
    };
    // Every failure here starts "web proxy:" (`ws_loop` prints those). None carries the credentials; a TLS error can name the proxy's host.
    through(host, port, p, tls).map_err(|e| format!("web proxy: {e}").into())
}

fn through(host: &str, port: u16, p: &Proxy, tls: impl FnOnce() -> crate::api::R<Arc<rustls::ClientConfig>>) -> crate::api::R<(Box<dyn Duplex>, Arc<TcpStream>)> {
    let handle = Arc::new(tcp(p.host(), p.port())?);
    let s = Shared(handle.clone());
    let mut stream: Box<dyn Duplex> = if p.protocol() == ProxyProtocol::Https {
        let name = rustls::pki_types::ServerName::try_from(p.host().trim_matches(['[', ']']).to_string())?;
        Box::new(rustls::StreamOwned::new(rustls::ClientConnection::new(tls()?, name)?, s))
    } else {
        Box::new(s)
    };
    connect(&mut stream, &format!("{host}:{port}"), p)?;
    Ok((stream, handle))
}

/// Ask the proxy for a tunnel to `target`. Reads byte by byte so nothing past the reply is taken from the tunnel.
fn connect(s: &mut impl Duplex, target: &str, p: &Proxy) -> io::Result<()> {
    let auth = if p.username().is_some() || p.password().is_some() {
        let pair = format!("{}:{}", p.username().unwrap_or_default(), p.password().unwrap_or_default());
        format!("Proxy-Authorization: Basic {}\r\n", BASE64_STANDARD.encode(pair))
    } else {
        String::new()
    };
    s.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{auth}\r\n").as_bytes())?;
    s.flush()?;
    let (mut reply, mut byte, started) = (Vec::new(), [0u8], Instant::now());
    while !reply.ends_with(b"\r\n\r\n") {
        if reply.len() >= REPLY_MAX || started.elapsed() >= TIMEOUT {
            return Err(io::Error::other("its reply is too long or too slow"));
        }
        s.read_exact(&mut byte)?;
        reply.push(byte[0]);
    }
    // only the status number is repeated: the rest of the reply is the proxy's text
    let status = reply.split(|b| b.is_ascii_whitespace()).nth(1).and_then(|c| std::str::from_utf8(c).ok()?.parse::<u16>().ok());
    match status.filter(|_| reply.starts_with(b"HTTP/1.")) {
        Some(200..=299) => Ok(()),
        Some(c) => Err(io::Error::other(format!("it refused the connection ({c})"))),
        None => Err(io::Error::other("it did not answer like a web proxy")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_lookup_is_given_up_on() {
        let (tx, rx) = mpsc::channel::<()>();
        let stuck = within(Duration::from_millis(20), move || rx.recv().map_err(io::Error::other));
        assert_eq!(stuck.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(within(Duration::from_secs(5), || Ok(7)).unwrap(), 7);
        drop(tx); // lets the left thread end
    }
    use std::net::TcpListener;
    use std::thread;

    /// A proxy that reads the request head, sends `reply`, then hands the socket to `then`. Returns its port and what it saw.
    fn fake<T: Send + 'static>(reply: &'static str, then: impl FnOnce(TcpStream) -> T + Send + 'static) -> (u16, thread::JoinHandle<(String, T)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(TIMEOUT)).unwrap();
            let (mut head, mut b) = (Vec::new(), [0u8]);
            while !head.ends_with(b"\r\n\r\n") {
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            s.write_all(reply.as_bytes()).unwrap();
            (String::from_utf8(head).unwrap(), then(s))
        });
        (port, t)
    }

    fn proxy(spec: &str) -> Proxy {
        Proxy::new(spec).unwrap()
    }

    #[test]
    fn which_connections_use_the_proxy() {
        let p = Proxy::builder(ProxyProtocol::Http).host("p").no_proxy("direct.example.com").no_proxy("*.corp.test").build().unwrap();
        let used = |url: &str| for_url(url, Some(&p)).is_some();
        assert!(used("wss://chat.example.com/api/v4/websocket"));
        assert!(!used("wss://direct.example.com/x"));
        assert!(!used("wss://chat.corp.test:8443/x"));
        assert!(!used("ws://localhost:8065/x"), "the token would be readable by the proxy");
        assert!(for_url("wss://chat.example.com/x", Some(&proxy("socks5://p:1"))).is_none());
        assert!(for_url("wss://chat.example.com/x", None).is_none());
    }

    #[test]
    fn a_websocket_runs_through_the_tunnel() {
        // the fake proxy plays the server too, inside the tunnel (plain ws, so no certificate is needed)
        let (port, t) = fake("HTTP/1.1 200 Connection established\r\nVia: x\r\n\r\n", |s| {
            let mut ws = tungstenite::accept(s).unwrap();
            ws.send(tungstenite::Message::text("hello")).unwrap();
        });
        let p = proxy(&format!("http://us%40er:p%3Aw@127.0.0.1:{port}"));
        let (mut ws, _) = crate::api::ws_connect("ws://chat.example.invalid/api/v4/websocket", Some(&p)).unwrap();
        assert_eq!(ws.read().unwrap().into_text().unwrap(), "hello");
        let (head, ()) = t.join().unwrap();
        let auth = BASE64_STANDARD.encode("us@er:p:w");
        assert_eq!(head, format!("CONNECT chat.example.invalid:80 HTTP/1.1\r\nHost: chat.example.invalid:80\r\nProxy-Authorization: Basic {auth}\r\n\r\n"));
    }

    #[test]
    fn tls_to_the_server_starts_inside_the_tunnel() {
        let (port, t) = fake("HTTP/1.1 200 OK\r\n\r\n", |mut s| {
            let mut first = [0u8];
            s.read_exact(&mut first).unwrap();
            first[0]
        });
        assert!(crate::api::ws_connect("wss://chat.example.invalid/x", Some(&proxy(&format!("127.0.0.1:{port}")))).is_err());
        let (head, first) = t.join().unwrap();
        assert!(head.starts_with("CONNECT chat.example.invalid:443 HTTP/1.1\r\n"));
        assert!(!head.contains("Authorization"), "{head}");
        assert_eq!(first, 0x16, "a TLS handshake, nothing readable");
    }

    #[test]
    fn an_https_proxy_is_spoken_to_over_tls() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = proxy(&format!("https://user:secret@127.0.0.1:{}", l.local_addr().unwrap().port())); // secret-ok (test value)
        let t = thread::spawn(move || {
            let mut first = [0u8];
            l.accept().unwrap().0.read_exact(&mut first).unwrap();
            first[0]
        });
        assert!(crate::api::ws_connect("wss://chat.example.invalid/x", Some(&p)).is_err());
        assert_eq!(t.join().unwrap(), 0x16, "the CONNECT and its credentials are never sent in the clear");
    }

    #[test]
    fn a_refusal_says_only_the_status() {
        for (reply, want) in [
            ("HTTP/1.1 407 Proxy Authentication Required\r\nX: y\r\n\r\n", "web proxy: it refused the connection (407)"),
            ("HTTP/1.1 401 no\r\n\r\n", "web proxy: it refused the connection (401)"), // not a sign-out (AuthFailed)
            ("SSH-2.0 200\r\n\r\n", "web proxy: it did not answer like a web proxy"),
            ("junk\r\n\r\n", "web proxy: it did not answer like a web proxy"),
        ] {
            let (port, t) = fake(reply, |_| ());
            let p = proxy(&format!("http://user:secret@127.0.0.1:{port}")); // secret-ok (test value)
            let e = crate::api::ws_connect("wss://chat.example.invalid/x", Some(&p)).err().unwrap();
            assert!(!e.is::<crate::api::AuthFailed>());
            assert_eq!(e.to_string(), want);
            t.join().unwrap();
        }
    }

    #[test]
    fn an_endless_reply_is_cut_off() {
        let (port, t) = fake("HTTP/1.1 200 OK\r\n", |mut s| {
            let _ = s.write_all(&[b'a'; REPLY_MAX + 1]);
        });
        let e = crate::api::ws_connect("wss://chat.example.invalid/x", Some(&proxy(&format!("127.0.0.1:{port}")))).err().unwrap();
        assert_eq!(e.to_string(), "web proxy: its reply is too long or too slow");
        t.join().unwrap();
    }
}
