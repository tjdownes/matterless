// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

#[test]
fn an_unreadable_scheduled_list_is_an_error() {
    use super::{listing, Value};
    assert!(listing(Value::Null).is_err() && listing(serde_json::json!([])).is_err());
    assert!(listing(serde_json::json!({})).is_ok());
}

#[test]
fn the_picture_is_sent_as_the_image_field() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut c = l.accept().unwrap().0;
        let (mut got, mut buf) = (Vec::new(), [0u8; 65536]);
        while !got.ends_with(b"42f6--\r\n") {
            let n = c.read(&mut buf).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&buf[..n]);
        }
        c.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}").unwrap();
        got
    });
    super::Client::from_token(&url, "t").unwrap().set_picture("me", &[7u8; 100_000]).unwrap();
    let got = server.join().unwrap();
    let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let (head, body) = (String::from_utf8_lossy(&got[..at]).to_ascii_lowercase(), &got[at..]);
    assert!(head.contains(&format!("content-length: {}\r\n", body.len())) && !head.contains("chunked"), "{head}");
    let (before, after) = super::around_image("matterless-picture-3f9c1d7a5b8e42f6", None, "picture");
    assert_eq!(body, [before.as_bytes(), &[7; 100_000], after.as_bytes()].concat());
    assert_eq!(super::around_image("E", None, "picture"), ("--E\r\nContent-Disposition: form-data; name=\"image\"; filename=\"picture\"\r\nContent-Type: application/octet-stream\r\n\r\n".into(), "\r\n--E--\r\n".into()));
}

#[test]
fn the_activity_report_is_never_manual() {
    let v: serde_json::Value = serde_json::from_str(&super::activity_message(2, false)).unwrap();
    assert_eq!(v, serde_json::json!({"seq": 2, "action": "user_update_active_status", "data": {"user_is_active": false, "manual": false}}));
    assert!(super::activity_message(3, true).contains(r#""user_is_active":true"#));
}

#[test]
fn only_a_lost_session_or_a_failed_sign_in_ends_the_connection() {
    let fatal = |s: &str| super::ws_fatal(&serde_json::from_str(s).unwrap());
    assert!(fatal(r#"{"status":"FAIL","seq_reply":1,"error":{"status_code":500}}"#));
    assert!(fatal(r#"{"status":"FAIL","error":{}}"#));
    assert!(fatal(r#"{"status":"FAIL","seq_reply":5,"error":{"status_code":401}}"#));
    assert!(!fatal(r#"{"status":"FAIL","seq_reply":5,"error":{"status_code":400}}"#));
    assert!(!fatal(r#"{"status":"OK","seq_reply":1}"#));
}

#[test]
fn a_post_or_put_without_a_body_is_still_a_post_or_put() {
    for (method, want) in [("POST", "POST"), ("PUT", "PUT"), ("DELETE", "DELETE"), ("GET", "GET"), ("PATCH", "PATCH"), ("HEAD", "GET")] {
        assert_eq!(super::verb(method), want);
    }
}

fn post(i: usize) -> super::Post {
    serde_json::from_value(serde_json::json!({"id": format!("p{i}"), "create_at": i, "user_id": "u", "channel_id": "c", "message": ""})).unwrap()
}

/// A thread of `n` posts (0 is the root) as a well-behaved server pages it; `repeat_cursor` makes each page start with the cursor post.
fn fake(n: usize, repeat_cursor: bool) -> impl FnMut(Option<(&str, i64)>) -> super::R<Vec<super::Post>> {
    move |from| {
        let start = from.map_or(0, |(_, at)| at as usize + usize::from(!repeat_cursor));
        Ok((start..n.min(start + super::THREAD_PAGE)).map(post).collect())
    }
}

fn ids(f: &super::ThreadFetch) -> Vec<&str> {
    f.posts.iter().map(|p| p.id.as_str()).collect()
}

#[test]
fn a_long_thread_keeps_its_root_and_the_newest_replies() {
    let mut v: Vec<_> = (0..10).map(post).collect();
    assert!(!super::keep_newest(&mut v, 10), "exactly at the cap: nothing dropped");
    assert!(super::keep_newest(&mut v, 4));
    assert_eq!(v.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p0", "p7", "p8", "p9"]);
}

#[test]
fn a_short_thread_is_read_whole() {
    for repeat in [false, true] {
        let f = super::page_thread(1000, 50, fake(450, repeat)).unwrap();
        assert_eq!((f.posts.len(), f.cut, f.newest_missing), (450, false, false), "repeat_cursor {repeat}");
    }
}

#[test]
fn a_server_that_ignores_the_paging_parameters_gives_the_thread_once() {
    let mut calls = 0;
    let f = super::page_thread(1000, 50, |_| {
        calls += 1;
        Ok((0..450).map(post).collect())
    })
    .unwrap();
    assert_eq!((f.posts.len(), calls, f.cut, f.newest_missing), (450, 2, false, false), "the second page adds nothing new and ends it");
}

#[test]
fn a_page_of_only_known_posts_ends_the_read_even_when_full() {
    let f = super::page_thread(1000, 50, |_| Ok((0..super::THREAD_PAGE).map(post).collect())).unwrap();
    assert_eq!((f.posts.len(), f.newest_missing), (super::THREAD_PAGE, false));
}

#[test]
fn a_thread_over_the_cap_drops_the_oldest_replies() {
    let f = super::page_thread(300, 50, fake(1000, false)).unwrap();
    assert!(f.cut && !f.newest_missing);
    assert_eq!(f.posts.len(), 300);
    assert_eq!((f.posts[0].id.as_str(), f.posts[1].id.as_str(), f.posts[299].id.as_str()), ("p0", "p701", "p999"));
}

#[test]
fn a_huge_thread_stops_at_the_page_limit_and_says_the_newest_are_missing() {
    let f = super::page_thread(1000, 50, fake(12_000, true)).unwrap();
    assert!(f.newest_missing && f.cut);
    assert_eq!(f.posts.len(), 1000);
    assert_eq!(ids(&f)[0], "p0");
    let last = f.posts.last().unwrap().create_at as usize;
    assert!((9_900..12_000).contains(&last), "{last}");
}

#[test]
fn a_paged_list_ends_keeps_what_it_read_and_says_what_is_missing() {
    use super::*;
    let rows = |from: usize, n: usize| (from..from + n).map(|i| serde_json::from_value(json!({"id": format!("c{i}"), "type": "O", "display_name": "", "name": ""})).unwrap()).collect::<Vec<Channel>>();
    let run = |answer: &dyn Fn(usize) -> R<Vec<Channel>>| {
        let mut asked = 0;
        let r = all_pages(|n| { asked += 1; answer(n) });
        (asked, r.map(|(l, note)| (l.len(), note.unwrap_or_default())).map_err(|e| e.to_string()))
    };
    assert_eq!(run(&|n| Ok(rows(n * BROWSE_PAGE, if n == 0 { BROWSE_PAGE } else { 1 }))), (2, Ok((BROWSE_PAGE + 1, String::new()))));
    assert_eq!(run(&|_| Ok(rows(0, BROWSE_PAGE))), (2, Ok((BROWSE_PAGE, String::new()))), "the same page again");
    assert_eq!(run(&|n| if n == 0 { Ok(rows(0, BROWSE_PAGE)) } else { Err("500".into()) }), (2, Ok((BROWSE_PAGE, "Some archived channels are missing: 500".into()))));
    assert_eq!(run(&|_| Err("403".into())), (1, Err("403".into())));
    assert_eq!(run(&|n| Ok(rows(n * BROWSE_PAGE, BROWSE_PAGE))), (25, Ok((BROWSE_MAX, "Only the first 5000 archived channels are listed.".into()))));
}

#[test]
fn someone_who_hides_their_last_activity_is_left_alone() {
    use serde_json::json;
    for (props, shown) in [(json!({"show_last_active": "false"}), false), (json!({"show_last_active": false}), false), (json!({"show_last_active": "true"}), true), (json!({}), true), (json!(null), true)] {
        assert_eq!(crate::api::shows_last_active(&json!({"props": props})), shown, "{props}");
    }
}

#[test]
fn completion_answers_drop_archived_channels_deactivated_people_and_other_kinds() {
    let v = serde_json::json!([
        {"id": "a", "display_name": "A", "name": "a", "type": "O"},
        {"id": "b", "display_name": "B", "name": "b", "type": "P"},
        {"id": "c", "display_name": "C", "name": "c", "type": "O", "delete_at": 5},
        {"id": "d", "display_name": "D", "name": "d", "type": "D"},
        {"id": "e", "display_name": "E", "name": "e", "type": "G"},
        "junk"
    ]);
    let names: Vec<String> = super::parse_completable_channels(&v).into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["a", "b"]);
    let people = serde_json::json!({"users": [{"id": "1", "username": "al"}, {"id": "2", "username": "gone", "delete_at": 9}], "out_of_channel": [{"id": "3", "username": "bo", "delete_at": 0}]});
    assert_eq!(super::parse_people(&people, "users").len(), 1);
    assert_eq!(super::parse_people(&people, "out_of_channel").len(), 1);
    assert!(super::parse_people(&people, "missing").is_empty());
}

#[test]
fn the_websocket_refuses_big_messages_and_frames() {
    let c = super::ws_config();
    assert_eq!((c.max_message_size, c.max_frame_size), (Some(4 << 20), Some(1 << 20)));
}

#[test]
fn the_failure_count_restarts_only_after_a_stable_link() {
    use std::time::Duration;
    assert_eq!(super::next_fails(0, false, Duration::ZERO), 1);
    assert_eq!(super::next_fails(2, false, Duration::from_secs(99)), 3);
    assert_eq!(super::next_fails(5, true, Duration::from_secs(60)), 1);
    assert_eq!(super::next_fails(5, true, Duration::from_secs(1)), 6); // flapping: keeps counting
    assert_eq!(super::next_fails(u32::MAX, false, Duration::ZERO), u32::MAX);
}

#[test]
fn thread_urls_check_their_ids() {
    assert_eq!(super::threads_url("t1", "", false).unwrap(), "/users/me/teams/t1/threads?per_page=25&extended=true&unread=false");
    assert!(super::threads_url("t1", "", true).unwrap().ends_with("&unread=true"));
    assert!(super::threads_url("t1", "p9", false).unwrap().ends_with("&before=p9"));
    assert!(super::threads_url("../x", "", false).is_err() && super::threads_url("t1", "a&b", false).is_err());
    assert_eq!(super::thread_path("t1", "r1", "/following").unwrap(), "/users/me/teams/t1/threads/r1/following");
    assert!(super::thread_path("t1", "r/1", "").is_err());
}

#[test]
fn channel_events_ask_for_a_refetch() {
    for e in ["channel_updated", "channel_converted", "channel_restored"] {
        let v = serde_json::from_str::<super::Value>(&format!(r#"{{"event":"{e}","data":{{}}}}"#)).unwrap();
        assert!(matches!(super::post_change_event(&v), Some(super::WsEvent::ChannelChanged(_))), "{e}");
    }
}

#[test]
fn a_change_of_a_channel_names_it() {
    // (as the server sends them: to the channel, or to the team with the channel in the data)
    for (event, to, data) in [("channel_updated", "c1", ""), ("channel_converted", "", "c1"), ("channel_restored", "", "c1")] {
        let e = super::json!({"event": event, "data": {"channel_id": data}, "broadcast": {"channel_id": to}});
        assert!(matches!(super::post_change_event(&e), Some(super::WsEvent::ChannelChanged(Some(c))) if c == "c1"), "{event}");
    }
}

#[test]
fn membership_events_name_their_user() {
    let ev = |e: &str, d: &str| serde_json::from_str::<super::Value>(&format!(r#"{{"event":"{e}","data":{d}}}"#)).unwrap();
    assert!(matches!(super::post_change_event(&ev("user_added", r#"{"user_id":"u1"}"#)), Some(super::WsEvent::ChannelMember(Some(u), None, None, false)) if u == "u1"));
    assert!(matches!(super::post_change_event(&ev("user_added", r#"{"user_id":"u1","team_id":"t1"}"#)), Some(super::WsEvent::ChannelMember(_, Some(t), None, false)) if t == "t1"));
    // to the removed user: channel_id and remover_id, no user_id; the channel-scoped copy names the user
    assert!(matches!(super::post_change_event(&ev("user_removed", r#"{"channel_id":"c","remover_id":"r"}"#)), Some(super::WsEvent::ChannelMember(None, None, Some(c), true)) if c == "c"));
    // everybody lost it, whether it is named by where the event goes or in its data
    for (to, data) in [("c1", "c1"), ("", "c1")] {
        let e = super::json!({"event": "channel_deleted", "data": {"channel_id": data}, "broadcast": {"channel_id": to}});
        assert!(matches!(super::post_change_event(&e), Some(super::WsEvent::ChannelMember(None, None, Some(c), true)) if c == "c1"));
    }
    assert!(matches!(super::post_change_event(&ev("user_removed", r#"{"user_id":"u2","remover_id":"r"}"#)), Some(super::WsEvent::ChannelMember(Some(u), None, None, true)) if u == "u2"));
}

#[test]
fn root_counts_replace_the_plain_ones_where_the_server_sends_them() {
    let mut v = serde_json::json!({"total_msg_count": 9, "total_msg_count_root": 4, "msg_count": 7, "msg_count_root": 3, "mention_count": 2, "mention_count_root": 0, "last_viewed_at": 5});
    super::rooted(&mut v);
    assert_eq!(v, serde_json::json!({"total_msg_count": 4, "total_msg_count_root": 4, "msg_count": 3, "msg_count_root": 3, "mention_count": 0, "mention_count_root": 0, "last_viewed_at": 5}));
    let mut old = serde_json::json!({"msg_count": 7});
    super::rooted(&mut old);
    super::rooted(&mut serde_json::json!("junk"));
    assert_eq!(old, serde_json::json!({"msg_count": 7}));
}

#[test]
fn a_user_reads_leniently() {
    let u: super::Me = serde_json::from_str(r#"{"id":"a","username":"b"}"#).unwrap();
    assert_eq!((u.first_name.as_str(), u.email.as_str()), ("", ""));
    let u: super::Me = serde_json::from_str(r#"{"id":"a","username":"b","first_name":null,"position":7,"nickname":"Nick","email":"x@y.z","roles":"system_user"}"#).unwrap();
    assert_eq!((u.first_name.as_str(), u.position.as_str(), u.nickname.as_str(), u.email.as_str()), ("", "", "Nick", "x@y.z"));
    let long = format!(r#"{{"id":"a","username":"b","position":"{}"}}"#, "p".repeat(5000));
    assert_eq!(serde_json::from_str::<super::Me>(&long).unwrap().position.chars().count(), 300);
}

#[test]
fn a_plain_http_server_is_never_reached_through_a_proxy() {
    let env = || ureq::Proxy::new("http://proxy.example.com:3128").ok();
    for local in ["localhost:8065", "127.0.0.1:8065", "[::1]:8065"] {
        let base = super::normalize(&format!("HTTP://{local}")).unwrap();
        assert!(super::proxy_for(&base, env()).is_none(), "{base}");
    }
    assert!(super::proxy_for("https://chat.example.com", env()).is_some());
    // and the agents that sign in are built that way (whatever the environment says)
    assert!(super::Client::from_token("http://localhost:8065", "t").unwrap().agent.config().proxy().is_none());
}

#[test]
fn both_connections_can_build_their_certificate_verifier() {
    assert!(super::ws_tls().is_ok());
    // ureq builds its own on the first https request: get as far as an answer that is not TLS
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        let mut c = l.accept().unwrap().0;
        // the whole hello (one record) first: closing with some of it unread resets the connection on Windows, losing the answer
        let mut head = [0; 5];
        c.read_exact(&mut head).unwrap();
        c.read_exact(&mut vec![0; u16::from_be_bytes([head[3], head[4]]).into()]).unwrap();
        c.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap();
    });
    let e = super::agent(&url, Default::default(), None).get(&url).call().unwrap_err().to_string();
    assert!(e.contains("InvalidContentType"), "{e}");
}

/// Needs the internet. Run with `cargo test -- --ignored`.
/// A good certificate is accepted; self-signed, expired, wrong-host and untrusted-root ones are refused *because of the certificate*
/// (not because the host was unreachable), over both HTTP (ureq) and the WebSocket's rustls config.
#[test]
#[ignore]
fn certificates_are_verified_against_the_os_store() {
    use std::io::{Read, Write};
    let handshake = |host: &str| -> Result<(), String> {
        let cfg = super::ws_tls().map_err(|e| e.to_string())?;
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        let mut conn = rustls::ClientConnection::new(cfg, name).map_err(|e| e.to_string())?;
        let mut tcp = std::net::TcpStream::connect((host, 443)).map_err(|e| format!("connect: {e}"))?;
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(15))).ok();
        let mut tls = rustls::Stream::new(&mut conn, &mut tcp);
        tls.write_all(format!("HEAD / HTTP/1.0\r\nHost: {host}\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 16];
        tls.read(&mut buf).map_err(|e| e.to_string())?;
        Ok(())
    };
    assert_eq!(handshake("github.com"), Ok(()), "the network must work for this test to mean anything");
    for bad in ["self-signed.badssl.com", "expired.badssl.com", "wrong.host.badssl.com", "untrusted-root.badssl.com"] {
        let e = handshake(bad).expect_err(bad);
        assert!(e.contains("invalid peer certificate"), "{bad}: expected a certificate error, got: {e}");
        let e = super::agent("https://github.com", Default::default(), None).get(format!("https://{bad}")).call().expect_err(bad).to_string();
        assert!(e.contains("invalid peer certificate"), "{bad} over ureq: expected a certificate error, got: {e}");
    }
    assert!(super::agent("https://github.com", Default::default(), None).get("https://github.com").call().is_ok());
}

#[test]
fn retry_after_is_read_and_bounded() {
    let wait = |pairs: &[(&'static str, &str)]| {
        let h = pairs.iter().map(|(k, v)| (ureq::http::HeaderName::from_static(k), v.parse().unwrap())).collect();
        super::retry_after(&h).as_secs()
    };
    assert_eq!(wait(&[("retry-after", "7")]), 7);
    assert_eq!(wait(&[("x-ratelimit-reset", "3")]), 3);
    assert_eq!(wait(&[("retry-after", "Wed, 21 Oct 2026 07:28:09 GMT"), ("date", "Wed, 21 Oct 2026 07:28:00 GMT")]), 9);
    for (hostile, want) in [("18446744073709551615", super::RETRY_AFTER_MAX), ("0", 1), ("-3", 5), ("soon", 5)] {
        assert_eq!(wait(&[("retry-after", hostile)]), want, "{hostile}");
    }
    assert_eq!(wait(&[]), 5);
}

#[test]
fn a_429_is_typed_and_a_post_is_sent_once() {
    let base = serve(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: 14\r\nConnection: close\r\n\r\nlimit exceeded".to_vec());
    let c = super::Client::from_token(&base, "t").unwrap();
    let e = c.send("abc", "", "hi", &[], &Default::default(), "p").expect_err("refused");
    assert_eq!(e.downcast_ref::<super::RateLimited>().map(|l| l.0.as_secs()), Some(2), "{e}");
    assert!(!super::is_client_error(e.as_ref()) && !super::is_unauthorized(e.as_ref()));
}

#[test]
fn reconnect_waits_grow_and_stay_bounded() {
    let secs = |fails, random| super::backoff(fails, random).as_millis() / 1000;
    assert_eq!([1, 2, 3, 4, 5, 6, u32::MAX].map(|n| secs(n, 0)), [3, 6, 12, 24, 48, 60, 60]);
    assert!(super::backoff(u32::MAX, u32::MAX) < std::time::Duration::from_secs(90));
    assert_ne!(super::backoff(2, 1), super::backoff(2, 2000));
}

#[test]
fn a_stopped_pause_returns_at_once() {
    assert!(!super::pause(std::time::Duration::from_secs(60), || true));
}

#[test]
fn ids_are_checked_before_they_reach_a_url() {
    assert!(super::safe_id("4sx8n3kqbfgx7dhz9yk8wm5eyr").is_ok());
    for bad in ["", "a/b", "a?b=1", "a b", "../x", "a#b"] {
        assert!(super::safe_id(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn empty_and_unordered_post_lists_parse() {
    assert!(super::oldest_first(r#"{"order":[],"posts":{}}"#).unwrap().is_empty()); // start of history
    let body = r#"{"order":[],"posts":{"b":{"id":"b","user_id":"u","channel_id":"c","message":"2","create_at":2},"a":{"id":"a","user_id":"u","channel_id":"c","message":"1","create_at":1}}}"#;
    let ids: Vec<String> = super::oldest_first(body).unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["a", "b"]);
}

#[test]
fn broken_attachment_metadata_never_fails_the_page() {
    let body = r#"{"order":["a"],"posts":{"a":{"id":"a","user_id":"u","channel_id":"c","message":"m","create_at":1,
        "metadata":{"files":[{"id":"f1","name":"x.png","size":5,"mime_type":"image/png","width":10,"height":20,"has_preview_image":true},
                             {"id":7,"name":null}, "nonsense", {"id":"f2","width":"wide"}]}}}}"#;
    let p = super::oldest_first(body).unwrap();
    assert_eq!(p[0].metadata.files.len(), 1); // only the well-formed entry survives
    assert_eq!(p[0].metadata.files[0].id, "f1");
    for weird in [r#""metadata":null"#, r#""metadata":"x""#, r#""metadata":{"files":"no"}"#, r#""metadata":{"files":null}"#] {
        let body = format!(r#"{{"order":["a"],"posts":{{"a":{{"id":"a","user_id":"u","channel_id":"c","message":"m",{weird}}}}}}}"#);
        assert!(super::oldest_first(&body).unwrap()[0].metadata.files.is_empty(), "{weird}");
    }
}

/// serde_json reads an object that begins with one of these keys in a way of its own when its feature `raw_value` or `arbitrary_precision` is
/// on, and any dependency can switch those on for the whole app (`deny.toml` forbids it). Then one post could fail its page, or pass off
/// a text as real props.
#[test]
fn a_key_that_serde_json_uses_itself_is_plain_data_in_a_post() {
    for key in ["$serde_json::private::RawValue", "$serde_json::private::Number"] {
        for value in ["1", "null", r#""{\"username\":\"mallory\"}""#, r#""12""#] {
            for field in ["props", "metadata"] {
                let body = format!(r#"{{"order":["b","a"],"posts":{{"a":{{"id":"a","user_id":"u","channel_id":"c","message":"m","{field}":{{"{key}":{value}}}}},
                    "b":{{"id":"b","user_id":"u","channel_id":"c","message":"m","props":{{"{key}":{value},"username":"bob"}}}}}}}}"#);
                let p = super::oldest_first(&body).unwrap_or_else(|e| panic!("{field} {key} {value}: {e}"));
                assert_eq!((p.len(), p[0].props.about.len(), p[1].props.about.as_slice()), (2, 0, ["bob".to_string()].as_slice()), "{field} {key} {value}");
            }
        }
    }
}

#[test]
fn acknowledgement_and_burn_events_are_read_and_junk_is_ignored() {
    let ev = |name: &str, data: &str| serde_json::from_str::<serde_json::Value>(&format!(r#"{{"event":"{name}","data":{data}}}"#)).unwrap();
    let id = "abcdefghijklmnopqrstuvwxyz";
    let data = format!(r#"{{"acknowledgement":"{{\"user_id\":\"{id}\",\"post_id\":\"{id}\",\"acknowledged_at\":5}}"}}"#);
    assert!(matches!(super::post_change_event(&ev("post_acknowledgement_added", &data)), Some(super::WsEvent::Ack(true, _))));
    assert!(matches!(super::post_change_event(&ev("post_acknowledgement_removed", &data)), Some(super::WsEvent::Ack(false, _))));
    assert!(super::post_change_event(&ev("post_acknowledgement_added", r#"{"acknowledgement":"{\"user_id\":\"../x\",\"post_id\":\"p\"}"}"#)).is_none());
    assert!(matches!(super::post_change_event(&ev("post_burned", &format!(r#"{{"post_id":"{id}"}}"#))), Some(super::WsEvent::PostDeleted(p, r)) if p == id && r.is_empty()));
    assert!(super::post_change_event(&ev("post_burned", r#"{"post_id":"../x"}"#)).is_none());
    // the author hears who opened the post; the reader's own copy of the event (no recipients) and odd values are ignored
    let post = format!(r#"{{"post":"{{\"id\":\"{id}\"}}","recipients":["{id}","../x",7]}}"#);
    assert!(matches!(super::post_change_event(&ev("post_revealed", &post)), Some(super::WsEvent::BurnRead(p, who)) if p == id && who == [id.to_string()]));
    assert!(super::post_change_event(&ev("post_revealed", &format!(r#"{{"post":"{{\"id\":\"{id}\"}}"}}"#))).is_none());
    assert!(matches!(super::post_change_event(&ev("burn_on_read_all_revealed", &format!(r#"{{"post_id":"{id}","sender_expire_at":9223372036854775807}}"#))), Some(super::WsEvent::BurnAllRead(p, at)) if p == id && at == 4_102_444_800_000));
    assert!(super::post_change_event(&ev("burn_on_read_all_revealed", &format!(r#"{{"post_id":"{id}"}}"#))).is_none());
}

#[test]
fn live_preference_events_keep_only_the_sidebar_ones_and_are_bounded() {
    let ev = |name: &str, key: &str, text: String| serde_json::json!({"event": name, "data": {key: text}});
    let list = r#"[{"category":"direct_channel_show","name":"u1","value":"false"},{"category":"tutorial_step","name":"u1","value":"x"}]"#;
    match super::post_change_event(&ev("preferences_changed", "preferences", list.into())) {
        Some(super::WsEvent::Prefs(l, false)) => assert_eq!(l.len(), 1),
        _ => panic!("changed"),
    }
    assert!(matches!(super::post_change_event(&ev("preferences_deleted", "preferences", list.into())), Some(super::WsEvent::Prefs(_, true))));
    let tone = r#"{"category":"emoji","name":"emoji_skintone","value":"1F3FB"}"#;
    assert!(matches!(super::post_change_event(&ev("preference_changed", "preference", tone.into())), Some(super::WsEvent::Prefs(l, false)) if l.len() == 1));
    let one = r#"{"category":"sidebar_settings","name":"limit_visible_dms_gms","value":"40"}"#;
    assert!(matches!(super::post_change_event(&ev("preference_changed", "preference", one.into())), Some(super::WsEvent::Prefs(l, false)) if l.len() == 1));
    assert!(super::post_change_event(&ev("preferences_changed", "preferences", r#"[{"category":"tutorial_step"}]"#.into())).is_none());
    assert!(super::post_change_event(&ev("preferences_changed", "preferences", r#"[{"category":"theme","name":"","value":"{}"}]"#.into())).is_some());
    assert!(super::post_change_event(&ev("preferences_changed", "preferences", "not json".into())).is_none());
    assert!(super::post_change_event(&ev("preferences_changed", "preferences", r#"[{"category":"favorite_channel","name":"c1","value":"true"}]"#.into())).is_some());
    let list = r#"[{"category":"flagged_post","name":"p1","value":"true"},{"category":"display_settings","name":"collapsed_reply_threads","value":"on"},{"category":"display_settings","name":"name_format","value":"username"}]"#;
    for event in ["preferences_changed", "preferences_deleted"] {
        assert!(matches!(super::post_change_event(&ev(event, "preferences", list.into())), Some(super::WsEvent::Prefs(l, d)) if l.len() == 2 && d == (event == "preferences_deleted")));
    }
    let shared = r#"[{"category":"display_settings","name":"military_time","value":"true"},{"category":"advanced_settings","name":"send_on_ctrl_enter","value":"true"},{"category":"advanced_settings","name":"formatting","value":"true"}]"#;
    assert!(matches!(super::post_change_event(&ev("preferences_changed", "preferences", shared.into())), Some(super::WsEvent::Prefs(l, false)) if l.len() == 2), "the settings the app shares with the account");
    let recent = r#"[{"category":"custom_status","name":"recent_custom_statuses","value":"[]"},{"category":"custom_status","name":"custom_status_modal_viewed","value":"1"}]"#;
    assert!(matches!(super::post_change_event(&ev("preferences_changed", "preferences", recent.into())), Some(super::WsEvent::Prefs(l, false)) if l.len() == 1 && l[0]["name"] == "recent_custom_statuses"));
    let viewed = serde_json::json!({"event": "multiple_channels_viewed", "data": {"channel_times": {"c1": 7, "../x": 8, "c2": "9"}}, "broadcast": {"user_id": "me"}});
    assert!(matches!(super::post_change_event(&viewed), Some(super::WsEvent::Viewed(u, l)) if u == "me" && l == [("c1".to_string(), 7)]));
    let added = |e: &str| super::post_change_event(&ev("emoji_added", "emoji", e.into()));
    assert!(matches!(added(r#"{"id":"e1","name":"party"}"#), Some(super::WsEvent::EmojiAdded(e)) if e.name == "party"));
    assert!(added(r#"{"id":"../x","name":"party"}"#).is_none() && added("nope").is_none());
    let many = format!("[{}]", vec![r#"{"category":"sidebar_settings","name":"a","value":"1"}"#; 500].join(","));
    assert!(matches!(super::post_change_event(&ev("preferences_changed", "preferences", many)), Some(super::WsEvent::Prefs(l, _)) if l.len() == super::PREFS_LIVE_MAX));
}

#[test]
fn post_change_events_are_parsed_and_junk_is_ignored() {
    let post = r#"{\"id\":\"p1\",\"user_id\":\"u\",\"channel_id\":\"c\",\"message\":\"hi\",\"root_id\":\"r1\",\"edit_at\":5}"#;
    let ev = |name: &str, data: &str| serde_json::from_str::<super::Value>(&format!(r#"{{"event":"{name}","data":{data}}}"#)).unwrap();
    match super::post_change_event(&ev("post_deleted", &format!(r#"{{"post":"{post}"}}"#))) {
        Some(super::WsEvent::PostDeleted(id, root)) => assert_eq!((id.as_str(), root.as_str()), ("p1", "r1")),
        _ => panic!("expected PostDeleted"),
    }
    match super::post_change_event(&ev("post_edited", &format!(r#"{{"post":"{post}"}}"#))) {
        Some(super::WsEvent::PostEdited(p)) => assert_eq!((p.message.as_str(), p.edit_at), ("hi", 5)),
        _ => panic!("expected PostEdited"),
    }
    match super::post_change_event(&ev("reaction_added", r#"{"reaction":"{\"user_id\":\"u\",\"post_id\":\"p1\",\"emoji_name\":\"+1\"}"}"#)) {
        Some(super::WsEvent::Reaction(true, r)) => assert_eq!((r.post_id.as_str(), r.emoji_name.as_str()), ("p1", "+1")),
        _ => panic!("expected Reaction"),
    }
    assert!(matches!(super::post_change_event(&ev("reaction_removed", r#"{"reaction":"{\"user_id\":\"u\",\"post_id\":\"p1\",\"emoji_name\":\"x\"}"}"#)), Some(super::WsEvent::Reaction(false, _))));
    assert!(super::post_change_event(&ev("reaction_added", r#"{"reaction":"{}"}"#)).is_none()); // no post or emoji: ignored
    match super::post_change_event(&serde_json::from_str(r#"{"event":"typing","data":{"user_id":"u1","parent_id":""},"broadcast":{"channel_id":"c1"}}"#).unwrap()) {
        Some(super::WsEvent::Typing(c, u)) => assert_eq!((c.as_str(), u.as_str()), ("c1", "u1")),
        _ => panic!("expected Typing"),
    }
    match super::post_change_event(&serde_json::from_str(r#"{"event":"status_change","data":{"user_id":"u1","status":"dnd"}}"#).unwrap()) {
        Some(super::WsEvent::Status(u, s, e)) => assert_eq!((u.as_str(), s.as_str(), e), ("u1", "dnd", None)),
        _ => panic!("expected Status"),
    }
    assert!(super::post_change_event(&serde_json::from_str(r#"{"event":"status_change","data":{"user_id":"../","status":"away"}}"#).unwrap()).is_none());
    match super::post_change_event(&serde_json::from_str(r#"{"event":"post_unread","data":{"last_viewed_at":99,"msg_count":4,"mention_count":1},"broadcast":{"channel_id":"c1"}}"#).unwrap()) {
        Some(super::WsEvent::Unread(c, at)) => assert_eq!((c.as_str(), at.last_viewed_at, at.msg_count, at.mention_count), ("c1", 99, 4, 1)),
        _ => panic!("no unread event"),
    }
    assert!(matches!(super::post_change_event(&serde_json::from_str(r#"{"event":"open_dialog","data":{"dialog":"{\"trigger_id\":\"t\",\"url\":\"u\"}"}}"#).unwrap()), Some(super::WsEvent::Dialog(_))));
    assert!(super::post_change_event(&serde_json::from_str(r#"{"event":"post_unread","data":{},"broadcast":{"channel_id":"../x"}}"#).unwrap()).is_none());
    match super::post_change_event(&serde_json::from_str(r#"{"event":"typing","data":{"user_id":"u1","parent_id":"root1"},"broadcast":{"channel_id":"c1"}}"#).unwrap()) {
        Some(super::WsEvent::Typing(c, u)) => assert_eq!((c.as_str(), u.as_str()), ("c1/root1", "u1")),
        _ => panic!("a reply box must be keyed by its thread"),
    }
    for not_typing in [r#"{"event":"typing","data":{"user_id":"u1","parent_id":"../x"},"broadcast":{"channel_id":"c1"}}"#, r#"{"event":"typing","data":{"user_id":"u1"},"broadcast":{}}"#, r#"{"event":"typing","data":{"user_id":"../x"},"broadcast":{"channel_id":"c1"}}"#] {
        assert!(super::post_change_event(&serde_json::from_str(not_typing).unwrap()).is_none(), "{not_typing}");
    }
    for e in ["thread_updated", "thread_follow_changed", "thread_read_changed"] {
        assert!(matches!(super::post_change_event(&ev(e, r#"{}"#)), Some(super::WsEvent::Threads)), "{e}");
    }
    let burn = |config: &str| super::post_change_event(&ev("config_changed", &format!(r#"{{"config":{config}}}"#)));
    assert!(matches!(burn(r#"{"EnableBurnOnRead":"true","FeatureFlagBurnOnRead":"true","BurnOnReadDurationSeconds":"600"}"#), Some(super::WsEvent::BurnOffered(true, 600))));
    assert!(matches!(burn(r#"{"EnableBurnOnRead":"false","FeatureFlagBurnOnRead":"true"}"#), Some(super::WsEvent::BurnOffered(false, _))));
    assert!(burn("{}").is_none() && burn("null").is_none());
    for e in ["scheduled_post_created", "scheduled_post_updated", "scheduled_post_deleted"] {
        assert!(matches!(super::post_change_event(&ev(e, "{}")), Some(super::WsEvent::Scheduled)), "{e}");
    }
    for e in ["sidebar_category_created", "sidebar_category_updated", "sidebar_category_deleted", "sidebar_category_order_updated"] {
        let live: serde_json::Value = serde_json::from_str(&format!(r#"{{"event":"{e}","data":{{}},"broadcast":{{"team_id":"t1"}}}}"#)).unwrap();
        assert!(matches!(super::post_change_event(&live), Some(super::WsEvent::Categories(t)) if t == "t1"), "{e}");
        let bad: serde_json::Value = serde_json::from_str(&format!(r#"{{"event":"{e}","data":{{}},"broadcast":{{"team_id":"../x"}}}}"#)).unwrap();
        assert!(super::post_change_event(&bad).is_none(), "{e}");
        assert!(matches!(super::post_change_event(&ev(e, "{}")), Some(super::WsEvent::Categories(t)) if t.is_empty()), "{e}"); // no team: every team
    }
    let eph = |id: &str| ev("ephemeral_message", &serde_json::json!({"post": serde_json::json!({"id": id, "user_id": "u", "channel_id": "c", "message": "m", "type": "system_ephemeral"}).to_string()}).to_string());
    assert!(matches!(super::post_change_event(&eph("p1")), Some(super::WsEvent::Ephemeral(p)) if p.id == "p1"));
    assert!(super::post_change_event(&eph("../x")).is_none());
    for junk in [ev("ephemeral_message", r#"{}"#), ev("post_edited", r#"{}"#), ev("post_edited", r#"{"post":"not json"}"#), ev("post_edited", r#"{"post":5}"#), ev("typing", r#"{}"#), ev("post_deleted", r#"{"post":"{}"}"#)] {
        assert!(super::post_change_event(&junk).is_none());
    }
}

#[test]
fn emoji_names_are_checked_before_they_reach_a_url() {
    for ok in ["+1", "-1", "smile", "tada", "thumbsup", "flag-us", "a_b", "100"] {
        assert!(super::valid_emoji_name(ok), "{ok}");
    }
    assert!(super::valid_emoji_name("PartyParrot")); // custom emoji may use capitals
    assert_eq!(super::reaction_path("u1", "p1", "+1").unwrap(), "/users/u1/posts/p1/reactions/+1");
    assert!(super::reaction_path("u1", "p/1", "x").is_err() && super::reaction_path("u1", "p1", "a b").is_err());
    for bad in ["", "a b", "a/b", "../x", "a?b", "a#b", "😄", "a%2Fb", &"x".repeat(65)] {
        assert!(!super::valid_emoji_name(bad), "{bad:?}");
    }
}

#[test]
fn malformed_reactions_are_skipped_not_fatal() {
    let body = r#"{"order":["a"],"posts":{"a":{"id":"a","user_id":"u","channel_id":"c","message":"m","create_at":1,
        "metadata":{"reactions":[{"user_id":"u1","post_id":"a","emoji_name":"+1"},{"emoji_name":5},"junk",
          {"user_id":"u2","post_id":"a","emoji_name":"bad name\n"},{"user_id":"u3","post_id":"a","emoji_name":"PartyParrot"}]}}}}"#;
    let p = super::oldest_first(body).unwrap();
    let names: Vec<&str> = p[0].metadata.reactions.iter().map(|r| r.emoji_name.as_str()).collect();
    assert_eq!(names, ["+1", "PartyParrot"]);
}

#[test]
fn refetch_policy_waits_out_a_flapping_server() {
    use super::{Refetch, refetch_policy};
    use std::time::Duration;
    assert_eq!(refetch_policy(false, Duration::ZERO), Refetch::No); // first connection: nothing was missed
    assert_eq!(refetch_policy(true, Duration::from_secs(60)), Refetch::Now);
    assert_eq!(refetch_policy(true, Duration::from_secs(1)), Refetch::Later);
}

#[test]
fn normalize_accepts_https_and_rejects_the_rest() {
    let n = super::normalize;
    assert_eq!(n("chat.example.com").unwrap(), "https://chat.example.com");
    assert_eq!(n("  https://Chat.Example.com/ ").unwrap(), "https://chat.example.com");
    assert_eq!(n("https://example.com:8065/mm/").unwrap(), "https://example.com:8065/mm");
    assert_eq!(n("http://localhost:8065").unwrap(), "http://localhost:8065");
    assert!(n("http://chat.example.com").is_err()); // would send the password in the clear
    assert!(n("ftp://chat.example.com").is_err());
    assert!(n("https://user:pw@chat.example.com").is_err());
    assert!(n("https://chat.example.com/?x=1").is_err());
    assert!(n("https://chat.example.com/#f").is_err());
    assert!(n("").is_err());
}

#[test]
fn pinned_and_saved_lists_are_newest_first_once_and_capped_and_flag_bodies_use_safe_ids() {
    let p = |id: &str, at: i64| format!(r#""{id}":{{"id":"{id}","channel_id":"c","user_id":"u","message":"m","create_at":{at},"is_pinned":true}}"#);
    let body = format!(r#"{{"order":["a","gone","b","a"],"posts":{{{},{}}}}}"#, p("a", 1), p("b", 5));
    let l: super::PostList = serde_json::from_str(&body).unwrap();
    let got = super::newest_of(l, 10);
    assert_eq!(got.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    assert!(got.iter().all(|x| x.is_pinned));
    let l: super::PostList = serde_json::from_str(&body).unwrap();
    assert_eq!(super::newest_of(l, 1).len(), 1);
    let v = super::flag_body("me1", "post1").unwrap();
    assert_eq!(v, serde_json::json!([{"user_id": "me1", "category": "flagged_post", "name": "post1", "value": "true"}]));
    assert!(super::flag_body("", "post1").is_err());
    assert!(super::flag_body("me1", "../x").is_err());
}

#[test]
fn search_results_keep_the_servers_order_skip_unsent_posts_and_are_capped() {
    let p = |id: &str| format!(r#""{id}":{{"id":"{id}","channel_id":"c","user_id":"u","message":"m","create_at":1}}"#);
    let body = format!(r#"{{"order":["b","gone","a"],"posts":{{{},{}}}}}"#, p("a"), p("b"));
    let l: super::PostList = serde_json::from_str(&body).unwrap();
    assert_eq!(super::newest_first(l).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    let ids: Vec<String> = (0..80).map(|i| format!("p{i}")).collect();
    let body = format!(r#"{{"order":{},"posts":{{{}}}}}"#, serde_json::to_string(&ids).unwrap(), ids.iter().map(|i| p(i)).collect::<Vec<_>>().join(","));
    assert_eq!(super::newest_first(serde_json::from_str(&body).unwrap()).len(), 50);
    assert!(super::newest_first(serde_json::from_str(r#"{"order":[],"posts":{}}"#).unwrap()).is_empty());
}

#[test]
fn a_member_update_says_whether_the_channel_is_muted() {
    let ev = |m: &str| super::post_change_event(&serde_json::json!({"event": "channel_member_updated", "data": {"channelMember": m}}));
    assert!(matches!(ev(r#"{"channel_id":"c1","user_id":"u1","notify_props":{"mark_unread":"mention"}}"#), Some(super::WsEvent::MemberMuted(c, u, p)) if c == "c1" && u == "u1" && p.muted()));
    assert!(matches!(ev(r#"{"channel_id":"c1","user_id":"u1","notify_props":{"mark_unread":"all","desktop":"none"}}"#), Some(super::WsEvent::MemberMuted(_, _, p)) if p == crate::notify::ChannelProps { desktop: crate::notify::Level::Nothing, ..Default::default() }));
    assert!(ev(r#"{"channel_id":"c1","user_id":"u1"}"#).is_none(), "no settings says nothing");
    assert!(ev(r#"{"channel_id":"../x","user_id":"u1","notify_props":{}}"#).is_none());
    assert!(ev("not json").is_none());
}

#[test]
fn user_updated_carries_a_custom_status_only_with_props() {
    let ev = |j: &str| super::post_change_event(&serde_json::from_str(j).unwrap());
    match ev(r#"{"event":"user_updated","data":{"user":{"id":"u1","props":{"customStatus":"{\"emoji\":\"calendar\",\"text\":\"Busy\"}"}}}}"#) {
        Some(super::WsEvent::UserProps(u, Some(c), None)) => assert_eq!((u.as_str(), c.text.as_str()), ("u1", "Busy")),
        _ => panic!("expected UserProps"),
    }
    assert!(matches!(ev(r#"{"event":"user_updated","data":{"user":{"id":"u1","props":{}}}}"#), Some(super::WsEvent::UserProps(_, None, None))), "props without a status clears it");
    let user = |p: &str| ev(&format!(r#"{{"event":"user_updated","data":{{"user":{{"id":"u1","username":"a","props":{{}},"notify_props":{p}}}}}}}"#));
    assert!(matches!(user(r#"{"desktop":"none"}"#), Some(super::WsEvent::UserProps(_, _, Some(m))) if m.notify_props.as_ref().unwrap()["desktop"] == "none"));
    assert!(matches!(user("{}"), Some(super::WsEvent::UserProps(_, _, None))) && matches!(user("null"), Some(super::WsEvent::UserProps(_, _, None))), "a trimmed copy says nothing");
    assert!(ev(r#"{"event":"user_updated","data":{"user":{"id":"u1"}}}"#).is_none(), "a trimmed user says nothing");
    // an account that never set a status: the server leaves its empty `props` out
    assert!(matches!(ev(r#"{"event":"user_updated","data":{"user":{"id":"u1","username":"a","notify_props":{"desktop":"none"}}}}"#), Some(super::WsEvent::UserProps(_, None, Some(_)))));
    assert!(ev(r#"{"event":"user_updated","data":{"user":{"id":"../","props":{}}}}"#).is_none());
    let me: super::Me = serde_json::from_str(r#"{"id":"u1","username":"a","props":{"customStatus":"{\"text\":\"x\"}"}}"#).unwrap();
    assert_eq!(me.custom_status.unwrap().text, "x");
    let odd: super::Me = serde_json::from_str(r#"{"id":"u1","username":"a","props":"junk"}"#).unwrap();
    assert!(odd.custom_status.is_none());
}

#[test]
fn only_the_four_known_statuses_can_be_sent() {
    let c = super::Client::from_token("https://localhost:1", "t").unwrap();
    for bad in ["", "Online", "busy", "online\n", "dnd; drop"] {
        assert_eq!(c.set_status("abc123", bad).unwrap_err().to_string(), "unknown status", "{bad:?}");
    }
}

#[test]
fn a_since_answer_tells_what_was_deleted_but_not_the_old_texts_of_edits() {
    let v = serde_json::json!({"order": ["new", "gone", "reply", "copy"], "posts": {
        "new": {"id": "new", "root_id": "", "delete_at": 0, "original_id": ""},
        "gone": {"id": "gone", "root_id": "", "delete_at": 9, "original_id": ""},
        "reply": {"id": "reply", "root_id": "new", "delete_at": 9},
        "copy": {"id": "copy", "root_id": "new", "delete_at": 9, "original_id": "new"}}});
    let mut gone = super::deleted_in(&v);
    gone.sort();
    assert_eq!(gone, [("gone", ""), ("reply", "new")].map(|(a, b)| (a.to_string(), b.to_string())));
    assert!(super::deleted_in(&serde_json::json!({"order": null, "posts": null})).is_empty());
}

#[test]
fn posts_come_out_oldest_first() {
    let body = r#"{"order":["b","a"],"posts":{
        "a":{"id":"a","user_id":"u","channel_id":"c","message":"first","create_at":1},
        "b":{"id":"b","user_id":"u","channel_id":"c","message":"second"}}}"#;
    let p = super::oldest_first(body).unwrap();
    assert_eq!(p.iter().map(|p| p.message.as_str()).collect::<Vec<_>>(), ["first", "second"]);
}

#[test]
fn favorite_and_mute_bodies_and_member_parsing() {
    let v = super::favorite_body("me1", "ch1").unwrap();
    assert_eq!(v, serde_json::json!([{"user_id": "me1", "category": "favorite_channel", "name": "ch1", "value": "true"}]));
    assert!(super::favorite_body("me1", "../x").is_err());
    assert!(super::favorite_body("", "ch1").is_err());
    assert_eq!(super::mute_props(true), serde_json::json!({"mark_unread": "mention"}));
    assert_eq!(super::mute_props(false), serde_json::json!({"mark_unread": "all"}));
    let m = |j: &str| serde_json::from_str::<super::Member>(j).unwrap().muted();
    assert!(m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":{"mark_unread":"mention","desktop":"default"}}"#));
    assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":{"mark_unread":"all"}}"#));
    assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":null}"#));
    assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0}"#));
    assert!(!m(r#"{"channel_id":"c","msg_count":1,"mention_count":0,"notify_props":{"mark_unread":5}}"#));
}

#[test]
fn a_browser_sign_in_takes_the_token_from_the_header() {
    let reply = b"HTTP/1.1 200 OK\r\nToken: sess\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec();
    assert_eq!(super::Client::login_desktop(&serve(reply), "code").unwrap().token(), "sess");
    let refused = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec();
    assert!(super::Client::login_desktop(&serve(refused), "code").is_err());
}

#[test]
fn only_mattermosts_own_401_is_about_my_session() {
    assert_eq!(super::Client::from_token("http://127.0.0.1:1", "t").unwrap().session_refused(), None);
    let answer = |status: &str, header: &str, body: &str| format!("HTTP/1.1 {status}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes();
    let (own, expired) = ("X-Version-Id: 12.2.1\r\n", r#"{"id":"api.context.session_expired.app_error"}"#);
    for (reply, noted, over) in [
        (answer("401 Unauthorized", own, expired), true, true),
        (answer("401 Unauthorized", own, r#"{"id":"api.context.mfa_required.app_error"}"#), true, false),
        (answer("401 Unauthorized", own, "no"), true, false),
        (answer("401 Unauthorized", "", expired), false, false),
        (answer("401 Unauthorized", "", "no"), false, false),
        (answer("404 Not Found", own, expired), false, false),
    ] {
        let ask = || super::Client::from_token(&serve(reply.clone()), "t").unwrap();
        assert_eq!(ask().session_refused(), Some(over));
        let c = ask();
        assert!(c.statuses(&["me".into()]).is_empty()); // (its error is swallowed)
        assert_eq!(c.clone().refused.load(super::Ordering::Relaxed), noted);
    }
}

/// A one-shot local server: reads the request, writes `reply`, closes.
pub(crate) fn serve(reply: Vec<u8>) -> String {
    crate::testhttp::serve(1, move |_| reply.clone())
}

/// A client of a local server that answers each path (after `/api/v4`) with what `answer` says, or 404.
fn client_of(answer: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> super::Client {
    let base = scripted(move |what, _| {
        Some(what.strip_prefix("GET /api/v4").and_then(&answer).map_or_else(|| reply("404 Not Found", 0, "{}"), |b| reply("200 OK", 0, &b)))
    });
    super::Client::from_token(&base, "t").unwrap()
}

/// The server has no empty list of preferences: it answers 404. One without its version is a proxy's, and says nothing about what I have.
#[test]
fn no_preferences_of_a_kind_are_an_empty_list_and_a_failure_is_not() {
    let none = client_of(|_| None);
    assert!(none.flagged_ids().unwrap().is_empty() && none.favorite_ids().unwrap().is_empty() && none.recent_emojis().unwrap().is_empty());
    assert_eq!(none.teams_order().unwrap(), "");
    let some = client_of(|path| Some(format!(r#"[{{"category":"x","name":"{}","value":"true"}}]"#, path.rsplit('/').next().unwrap())));
    assert_eq!(some.favorite_ids().unwrap(), ["favorite_channel"]);
    let base = scripted(|_, _| Some(reply("500 Internal Server Error", 0, "{}")));
    let broken = super::Client::from_token(&base, "t").unwrap();
    assert!(broken.flagged_ids().is_err() && broken.favorite_ids().is_err() && broken.teams_order().is_err());
    let base = scripted(|_, _| Some(reply("404 Not Found", 0, "{}").replace("X-Version-Id: 12\r\n", "")));
    let proxy = super::Client::from_token(&base, "t").unwrap();
    assert!(proxy.flagged_ids().is_err() && proxy.favorite_ids().is_err() && proxy.recent_emojis().is_err() && proxy.teams_order().is_err());
    assert!(proxy.my_status("me").is_err() && proxy.brand_image().is_err());
    assert!(none.my_status("me").is_ok() && none.brand_image().unwrap().is_none());
}

#[test]
fn the_messages_around_one_are_a_page_before_it_and_a_page_after() {
    let page = |ids: &[&str]| {
        let posts: serde_json::Map<String, serde_json::Value> = ids.iter().map(|i| (i.to_string(), serde_json::json!({"id": i, "user_id": "u", "channel_id": "c1", "message": "m", "create_at": i[1..].parse::<i64>().unwrap()}))).collect();
        serde_json::json!({"order": ids.iter().rev().collect::<Vec<_>>(), "posts": posts}).to_string()
    };
    let c = client_of(move |path| {
        Some(match path {
            "/channels/c1/posts?per_page=60&before=p3" => page(&["p1", "p2"]),
            "/channels/c1/posts?per_page=60&after=p2" => page(&["p3", "p4"]),
            "/channels/c1/posts?per_page=60&before=p1" => page(&[]),
            "/channels/c1/posts?per_page=60&after=p1" => page(&["p2", "p3"]),
            "/posts/p1" => r#"{"id":"p1","user_id":"u","channel_id":"c1","message":"m","create_at":1}"#.to_string(),
            _ => return None,
        })
    });
    let ids = |id: &str| c.posts_around("c1", id).map(|(p, more)| (p.into_iter().map(|p| p.id).collect::<Vec<_>>().join(" "), more)).unwrap();
    assert_eq!(ids("p3"), ("p1 p2 p3 p4".into(), true));
    assert_eq!(ids("p1"), ("p1 p2 p3".into(), false));
    assert!(c.posts_around("c1", "../x").is_err());
}

#[test]
fn an_old_server_says_where_a_message_is_by_its_channel() {
    use crate::permalink::Link;
    let c = client_of(|path| {
        Some(match path {
            "/posts/p1" => r#"{"id":"p1","user_id":"u","channel_id":"c1","message":"m"}"#.to_string(),
            "/channels/c1" => r#"{"id":"c1","team_id":"t2","type":"P","display_name":"Plans","name":"plans"}"#.to_string(),
            "/users/username/ann.lee" => r#"{"id":"u9","username":"ann.lee"}"#.to_string(),
            _ => return None,
        })
    });
    let p = c.locate("t1", &Link::Post("p1".into())).unwrap();
    assert!(p.team == "t2" && p.channel == "c1" && p.in_team && p.in_channel && !p.open);
    assert!(c.locate("t1", &Link::Post("p2".into())).is_err());
    assert_eq!(c.locate("t1", &Link::Person("ann.lee".into())).unwrap().channel, "u9");
    assert!(c.locate("t1", &Link::Person("../me".into())).is_err());
}

/// A server that begins to answer and then says nothing more, and a sign that it did.
pub(crate) fn stuck(reply: &'static [u8]) -> (String, std::sync::mpsc::Receiver<std::net::TcpStream>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            std::io::Write::write_all(&mut c, reply).unwrap();
            if tx.send(c).is_err() {
                break;
            }
        }
    });
    (url, rx)
}

/// The limit for all of it grows with the size, and does not wait for a server that went silent.
#[test]
fn a_large_download_may_take_long_but_not_be_silent() {
    assert_eq!((super::download_secs(0), super::download_secs(1 << 30)), (600, 4696));
    let (url, there) = stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome");
    let t = std::time::Instant::now();
    assert!(super::Client::from_token(&url, "t").unwrap().download_to("abc", 1 << 30, &mut vec![]).is_err());
    assert!((super::SILENCE..super::SILENCE * 10).contains(&t.elapsed()) && there.try_recv().is_ok());
}

#[test]
fn a_cancelled_download_ends_at_once_even_if_the_server_is_silent() {
    use super::{Arc, Cancel, CancelOnDrop, Client, Duration};
    use std::time::Instant;
    for reply in [&b""[..], b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\nsome"] {
        let (url, there) = stuck(reply);
        let cancel = Arc::new(Cancel::default());
        let c = Client::from_token(&url, "t").unwrap().until(&cancel);
        let get = std::thread::spawn(move || c.file_bytes("abc", 1000).map_err(|e| e.to_string()));
        let _open = there.recv().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!get.is_finished());
        let t = Instant::now();
        drop(CancelOnDrop(cancel.clone()));
        assert!(get.join().unwrap().is_err() && t.elapsed() < Duration::from_secs(5) && cancel.is_on());
        // too late to begin
        assert!(Client::from_token(&url, "t").unwrap().until(&cancel).file_bytes("abc", 1000).is_err());
        assert!(there.try_recv().is_err());
    }
}

/// A local server that hands every request, with its body, to `handle` ("POST /api/v4/posts") and writes back the whole answer it gives.
/// None: it hangs up without a word.
pub(crate) fn scripted(handle: impl Fn(&str, &str) -> Option<String> + Send + Sync + 'static) -> String {
    use std::io::Write;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let handle = std::sync::Arc::new(handle);
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let handle = handle.clone();
            std::thread::spawn(move || {
                let r = crate::testhttp::read(&mut std::io::BufReader::new(s.try_clone().unwrap())).unwrap();
                if let Some(answer) = handle(&r.line, &String::from_utf8(r.body).unwrap()) {
                    let _ = s.write_all(answer.as_bytes());
                }
            });
        }
    });
    url
}

/// `body` as a whole answer with `status`, and `clock` (ms) in its `Date`.
pub(crate) fn reply(status: &str, clock: i64, body: &str) -> String {
    let date = jiff::Timestamp::from_millisecond(clock).unwrap().strftime("%a, %d %b %Y %H:%M:%S GMT");
    format!("HTTP/1.1 {status}\r\nDate: {date}\r\nX-Version-Id: 12\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

#[test]
fn a_refused_look_at_the_common_teams_is_known_as_a_403() {
    use super::{Client, status};
    let ask = |code: &'static str, body: &'static str| {
        let url = scripted(move |what, _| (what == "GET /api/v4/channels/g1/common_teams").then(|| reply(code, 0, body)));
        Client::from_token(&url, "t").unwrap().common_teams("g1").map_err(|e| e.to_string())
    };
    assert_eq!(status(&ask("403 Forbidden", r#"{"id":"api.context.permissions.app_error","message":"No."}"#).unwrap_err()), Some(403));
    assert_eq!(ask("200 OK", r#"[{"id":"t1"}]"#).unwrap()[0]["id"], "t1");
    assert!(ask("200 OK", "[{").is_err(), "a cut answer is not an empty list");
}

/// What a posting test server was asked and holds. Its clock runs an hour ahead of this computer's.
#[derive(Default)]
struct Posting {
    /// The pending id of every `POST /posts`.
    tries: Vec<String>,
    posts: Vec<serde_json::Value>,
}
const AHEAD: i64 = 3_600_000;

/// `lose`: what becomes of the first try's message, whose answer never comes: Some(true): it is posted.
fn posting(posts: Vec<serde_json::Value>, lose: Option<bool>) -> (super::Client, std::sync::Arc<std::sync::Mutex<Posting>>) {
    let state = std::sync::Arc::new(std::sync::Mutex::new(Posting { posts, ..Default::default() }));
    let held = state.clone();
    let base = scripted(move |what, body| {
        let (now, mut s) = (jiff::Timestamp::now().as_millisecond() + AHEAD, held.lock().unwrap());
        if what == "POST /api/v4/posts" {
            let mut post: serde_json::Value = serde_json::from_str(body).unwrap();
            s.tries.push(post["pending_post_id"].as_str().unwrap().into());
            let first = s.tries.len() == 1;
            (post["id"], post["user_id"], post["create_at"]) = (format!("new{}", s.posts.len()).into(), "me".into(), now.into());
            if !first || lose != Some(false) {
                s.posts.push(post.clone());
            }
            return (!first || lose.is_none()).then(|| reply("201 Created", now, &post.to_string()));
        }
        let Some(since) = what.strip_prefix("GET /api/v4/channels/c1/posts?since=") else { return Some(reply("200 OK", now, "{}")) };
        let since: i64 = since.parse().unwrap();
        // (not stored by the server: `pending_post_id`)
        let found: serde_json::Map<_, _> = s.posts.iter().filter(|p| p["create_at"].as_i64().unwrap() > since).map(|p| (p["id"].as_str().unwrap().into(), { let mut p = p.clone(); p["pending_post_id"] = "".into(); p })).collect();
        Some(reply("200 OK", now, &serde_json::json!({"order": [], "posts": found}).to_string()))
    });
    (super::Client::from_token(&base, "t").unwrap(), state)
}

fn say(c: &super::Client, text: &str, ago_ms: i64) -> super::R<super::Post> {
    c.send("c1", "", text, &[], &Default::default(), &format!("me:{}:1", jiff::Timestamp::now().as_millisecond() - ago_ms))
}

fn held(id: &str, text: &str, ago_ms: i64) -> serde_json::Value {
    serde_json::json!({"id": id, "user_id": "me", "channel_id": "c1", "root_id": "", "message": text, "create_at": jiff::Timestamp::now().as_millisecond() + AHEAD - ago_ms})
}

#[test]
fn a_message_whose_answer_was_lost_is_posted_once() {
    for arrived in [true, false] {
        let (c, server) = posting(vec![held("old", "hi", 20_000)], Some(arrived));
        let p = say(&c, "hi", 0).unwrap();
        let s = server.lock().unwrap();
        assert_eq!((s.posts.len(), p.id.as_str()), (2, "new1"), "arrived: {arrived}");
        assert_eq!(s.tries.len(), if arrived { 1 } else { 2 });
        assert!(s.tries.iter().all(|t| *t == s.tries[0]), "always under the same id");
    }
}

#[test]
fn a_late_retry_is_not_posted_again_when_the_first_try_arrived() {
    // the first try is a minute old: the server has forgotten its pending id
    let (c, server) = posting(vec![held("before", "hi", 90_000), held("mine", "hi", 59_000)], None);
    let p = say(&c, "hi", 60_000).unwrap();
    assert!(p.id == "mine" && p.pending_post_id.starts_with("me:"), "{}", p.pending_post_id);
    assert!(server.lock().unwrap().tries.is_empty());
    // now that one is known: the same words again are another message
    assert_eq!(say(&c, "hi", 60_000).unwrap().id, "new2");
    assert_eq!(say(&c, "something else", 60_000).unwrap().id, "new3");
    // it cannot be asked: nothing is sent
    let sent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = sent.clone();
    let base = scripted(move |what, _| {
        seen.fetch_or(what.starts_with("POST"), super::Ordering::Relaxed);
        Some(reply("500 Internal Server Error", 0, "{}"))
    });
    assert!(say(&super::Client::from_token(&base, "t").unwrap(), "hi", 60_000).is_err() && !sent.load(super::Ordering::Relaxed));
}

#[test]
fn a_first_try_is_known_again_behind_the_image_proxy_and_with_a_slightly_earlier_date() {
    let proxied = |url: &str| format!("https://chat.example/sub/api/v4/image?url={}", url::form_urlencoded::byte_serialize(url.as_bytes()).collect::<String>());
    let (a, b) = ("https://x.example/a%20b.png?s=1&t=2+3", "http://y.example/c_(1).png");
    let typed = format!("100% see ![one]({a}) and ![two](http://y.example/c_\\(1\\).png \"t\") ![mine](https://chat.example/\u{fc}.png)");
    let stored = format!("100% see ![one]({}) and ![two]({} \"t\") ![mine](https://chat.example/%C3%BC.png)", proxied(a), proxied(b));
    let (c, server) = posting(vec![held("mine", &stored, 63_000)], None);
    assert_eq!(say(&c, &typed, 60_000).unwrap().id, "mine");
    assert!(server.lock().unwrap().tries.is_empty());
    // another picture is another message
    let (c, _) = posting(vec![held("mine", &stored, 59_000)], None);
    assert_eq!(say(&c, &typed.replace("a%20b", "z"), 60_000).unwrap().id, "new1");
}

#[test]
fn one_send_ends_within_its_window_however_slow_the_server_is() {
    let base = scripted(|what, _| {
        std::thread::sleep(std::time::Duration::from_secs(if what.contains("ping") { 4 } else { 20 }));
        Some(reply("200 OK", jiff::Timestamp::now().as_millisecond(), "{}"))
    });
    let started = std::time::Instant::now();
    assert!(say(&super::Client::from_token(&base, "t").unwrap(), "hi", 60_000).is_err());
    assert!(started.elapsed() < super::SEND_WINDOW + std::time::Duration::from_secs(2), "{:?}", started.elapsed());
}

#[test]
fn a_refused_message_or_an_unreachable_server_fails_at_once() {
    let started = std::time::Instant::now();
    for status in ["403 Forbidden", "500 Internal Server Error"] {
        let base = scripted(move |_, _| Some(reply(status, 0, "{}")));
        assert!(say(&super::Client::from_token(&base, "t").unwrap(), "hi", 0).unwrap_err().to_string().starts_with(&status[..3]));
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(1), "no waiting");
    // (Windows takes about 2 s to say that a closed local port refuses: the system retries the connection itself)
    let started = std::time::Instant::now();
    assert!(say(&super::Client::from_token("http://127.0.0.1:1", "t").unwrap(), "hi", 0).is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "one try, no look, no second send");
    // but once an answer was lost, "I am still at it" and no connection settle nothing
    for (said, first, later) in [("500 Internal Server Error: x", false, true), ("502 Bad Gateway: x", true, true), ("403 Forbidden: x", false, false)] {
        let e: Box<dyn std::error::Error> = said.into();
        assert_eq!([false, true].map(|lost| super::answer_lost(e.as_ref(), lost)), [first, later], "{said}");
    }
    assert_eq!([false, true].map(|lost| super::answer_lost(&ureq::Error::HostNotFound, lost)), [false, true]);
    assert!(super::answer_lost(&ureq::Error::Timeout(ureq::Timeout::Global), false));
}

#[test]
fn a_401_the_image_proxy_passes_on_says_nothing_about_my_session() {
    let base = scripted(|_, _| Some(reply("401 Unauthorized", 0, "")));
    let c = super::Client::from_token(&base, "t").unwrap();
    assert!(c.proxied_image("https://other.example/a.png").is_err() && !c.refused.load(super::Ordering::Relaxed));
    assert!(c.avatar("u1").is_err() && c.refused.load(super::Ordering::Relaxed), "a picture of Mattermost's own counts");
}

#[test]
fn a_quiet_connection_ticks_after_connecting_and_then_every_few_seconds() {
    use super::WsEvent;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
        ws.send(super::Message::text(r#"{"event":"hello","data":{}}"#)).unwrap();
        while ws.read().is_ok() {} // says nothing more
    });
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (mut connected, mut ticks) = (None, Vec::new());
    super::ws_loop(super::Client::from_token(&url, "t").unwrap(), stop.clone(), |e| match e {
        WsEvent::Connected => connected = Some(std::time::Instant::now()),
        WsEvent::Tick => {
            ticks.extend(connected.map(|t| t.elapsed()));
            stop.store(ticks.len() == 3, std::sync::atomic::Ordering::Relaxed);
        }
        _ => {}
    });
    assert!(ticks[0] < std::time::Duration::from_secs(1), "{ticks:?}");
    // each read ends after WS_TICK, not after the 30 s of the handshake (as it did on Windows)
    assert!(ticks[2] < std::time::Duration::from_secs(15), "{ticks:?}");
}

#[test]
fn the_emoji_form_has_the_json_field_and_the_picture() {
    let (before, after) = super::around_image("E", Some("{\"name\":\"a\"}"), "emoji.gif");
    assert_eq!([before.as_bytes(), b"abc", after.as_bytes()].concat(), b"--E\r\nContent-Disposition: form-data; name=\"emoji\"\r\n\r\n{\"name\":\"a\"}\r\n--E\r\nContent-Disposition: form-data; name=\"image\"; filename=\"emoji.gif\"\r\nContent-Type: application/octet-stream\r\n\r\nabc\r\n--E--\r\n");
}

#[test]
fn upload_streams_exactly_the_stated_length() {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut c = l.accept().unwrap().0;
        let mut got = Vec::new();
        let mut buf = [0u8; 65536];
        while got.windows(4).position(|w| w == b"\r\n\r\n").is_none_or(|at| got.len() < at + 4 + 300_000) {
            let n = c.read(&mut buf).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&buf[..n]);
        }
        let body = r#"{"file_infos":[{"id":"abc"}]}"#;
        write!(c, "HTTP/1.1 201 Created\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        got
    });
    let c = super::Client::from_token(&url, "t").unwrap();
    // the file grew after its size was taken: only the stated bytes go
    assert_eq!(c.upload("ch1", "a.bin", &[7u8; 300_010][..], 300_000).unwrap(), "abc");
    let got = server.join().unwrap();
    let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&got[..at]).to_ascii_lowercase();
    assert!(head.contains("content-length: 300000") && !head.contains("chunked"), "{head}");
    assert_eq!(got.len() - at - 4, 300_000);
    // a file that shrank fails instead of leaving the server waiting
    let c = super::Client::from_token(&serve(Vec::new()), "t").unwrap();
    assert!(c.upload("ch1", "a.bin", &[7u8; 10][..], 300_000).unwrap_err().to_string().contains("changed"));
}

#[test]
fn my_roles_are_asked_once_and_a_failure_is_not_kept() {
    let ok = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
    let c = super::Client::from_token(&serve(ok(r#"{"roles":"system_user","email":"x"}"#)), "t").unwrap();
    let first = c.roles_kept("/users/me").unwrap();
    assert_eq!(first, serde_json::json!({"roles": "system_user"}));
    assert_eq!(c.clone().roles_kept("/users/me").unwrap(), first, "the server answers once only");
    assert!(c.roles_kept("/teams/t/members/me").is_err() && c.kept.lock().unwrap().len() == 1);
}

#[test]
fn server_error_text_is_one_short_clean_line() {
    let hostile = format!("500: a\u{202e}b\nc\u{200b}d{}", "x".repeat(10_000));
    let shown = crate::clean_to(&hostile, crate::ERR_MAX);
    assert!(shown.chars().count() <= crate::ERR_MAX + 1 && shown.starts_with("500: abcd") && !shown.contains(['\n', '\u{202e}', '\u{200b}']));
}

fn saved_names(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

#[test]
fn a_download_over_the_limit_or_cut_short_is_an_error_and_leaves_nothing() {
    let dir = std::env::temp_dir().join(format!("matterless-dl-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let run = |reply: Vec<u8>, max: u64| {
        let c = super::Client::from_token(&serve(reply), "t").unwrap();
        crate::files::save_file(&dir, true, "big.bin", |f| c.download_to("abc", max, f).map(|_| ()).map_err(|e| std::io::Error::other(e.to_string())))
    };
    // no Content-Length, closes after more than the limit
    let mut big = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
    big.extend(std::iter::repeat_n(b'x', 5000));
    assert!(run(big, 100).is_err());
    // Content-Length says 1000 but the connection ends after 5 bytes
    assert!(run(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nhello".to_vec(), 100).is_err());
    // Content-Length above the limit
    let mut huge = b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n".to_vec();
    huge.extend(std::iter::repeat_n(b'x', 5000));
    assert!(run(huge, 100).is_err());
    // refused by what it says, before any of it is read (the server sends nothing more)
    let (url, _there) = stuck(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n");
    let e = super::Client::from_token(&url, "t").unwrap().download_to("abc", 100, &mut vec![]).unwrap_err();
    assert!(e.to_string().contains("larger than"), "{e}");
    // a refusal
    assert!(run(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(), 100).is_err());
    assert_eq!(saved_names(&dir), Vec::<String>::new(), "nothing, not even a temp file, stays");
    // and an honest one works
    let ok = run(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_vec(), 100).unwrap();
    assert_eq!(std::fs::read(&ok).unwrap(), b"hello");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_failing_server_or_gateway_leaves_the_outcome_unknown() {
    let lost: Box<dyn std::error::Error> = Box::new(ureq::Error::ConnectionFailed);
    assert!(super::may_have_happened(lost.as_ref()));
    for (said, unknown) in [("500 Internal Server Error: x", true), ("502 Bad Gateway: x", true), ("503 Service Unavailable: x", true), ("504 Gateway Timeout: x", true), ("400 Bad Request: x", false), ("403 Forbidden: x", false), ("501 Not Implemented: x", false)] {
        let e: Box<dyn std::error::Error> = said.into();
        assert_eq!(super::may_have_happened(e.as_ref()), unknown, "{said}");
    }
}

#[test]
fn the_status_of_a_refusal_is_read_from_its_words() {
    use super::{Client, RateLimited, status};
    let refusal = |line: &'static str| {
        let base = scripted(move |_, _| Some(reply(line, 0, r#"{"message":"500 is not my status"}"#)));
        status(&Client::from_token(&base, "t").unwrap().get_value("/x").unwrap_err().to_string())
    };
    assert_eq!(["403 Forbidden", "404 Not Found", "501 Not Implemented", "599 Odd"].map(refusal), [403, 404, 501, 599].map(Some));
    assert_eq!(status(&RateLimited(std::time::Duration::from_secs(5)).to_string()), Some(429));
    for other in ["", "timeout: global", "http status: 404", "é404", "4040 x", "40 x", "99999999 x", "the server said 404"] {
        assert_eq!(status(other), None, "{other}");
    }
}
