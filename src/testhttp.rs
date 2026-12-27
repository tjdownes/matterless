// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Tests: the one HTTP server on this computer. (Those of `servers_live`, `wsproxy` and a few tests in `api` are their own: they speak
//! WebSocket, CONNECT or TLS, check the raw bytes, go silent, or answer several connections at once.)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

pub struct Request {
    /// "GET /api/v4/users/me"
    pub line: String,
    /// The header lines as sent.
    pub head: Vec<String>,
    pub body: Vec<u8>,
}

/// Answers the first `connections` connections, one request each, with the raw bytes `reply` gives. The address.
pub fn serve(connections: usize, mut reply: impl FnMut(Request) -> Vec<u8> + Send + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut l = Some(l);
        for n in 1..=connections {
            let mut c = BufReader::new(l.as_ref().unwrap().accept().unwrap().0);
            if n == connections {
                l = None; // one more must be refused, not wait in the backlog
            }
            // (read to its end: closing with a part unread resets the connection on Windows, losing the reply)
            if let Ok(r) = read(&mut c) {
                let _ = c.get_mut().write_all(&reply(r)); // the client may have hung up
            }
        }
    });
    url
}

/// A whole reply, as Mattermost sends it: with its version.
pub fn answer(status: u16, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} X\r\nX-Version-Id: 12\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// One request.
pub fn read(c: &mut BufReader<TcpStream>) -> std::io::Result<Request> {
    let line = |c: &mut BufReader<TcpStream>| {
        let mut s = String::new();
        c.read_line(&mut s).map(|_| s.trim_end().to_string())
    };
    let first = line(c)?.trim_end_matches(" HTTP/1.1").to_string();
    let mut head = vec![];
    loop {
        match line(c)? {
            l if l.is_empty() => break,
            l => head.push(l),
        }
    }
    let header = |name: &str| head.iter().filter_map(|h| h.split_once(": ")).find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1);
    let mut body = vec![0; header("content-length").map_or(0, |n| n.parse().unwrap())];
    c.read_exact(&mut body)?;
    if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        loop {
            let mut chunk = vec![0; usize::from_str_radix(&line(c)?, 16).unwrap() + 2];
            c.read_exact(&mut chunk)?;
            if chunk.len() == 2 {
                break;
            }
            body.extend_from_slice(&chunk[..chunk.len() - 2]);
        }
    }
    Ok(Request { line: first, head, body })
}
