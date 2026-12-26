// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The whole app: signing out ends the session on the server, and the next account sees nothing of the one before.

use super::device::{Device, rest, until};
use super::*;

#[test]
#[ignore = "needs the local test server"]
fn after_a_sign_out_the_next_account_sees_nothing_of_the_first() {
    let Some(s) = Server::get() else { return };
    let (alice, first, second) = (s.login("alice"), person(&s), person(&s));
    let team = alice.teams().unwrap().into_iter().find(|t| t.name == "test").expect("team").id;
    let mark = unique(); // in every text of the first account
    let channel = Room(alice.clone(), alice.create_channel(&team, &unique(), &format!("Room {mark}"), "", true).unwrap());
    alice.add_channel_member(&channel.id, &first.id).unwrap();
    send(&alice, &channel.id, "", &format!("message {mark}"));
    // its own session, whose token is known here
    let session = Client::login(&s.url, &first.name, &first.password, "").unwrap();
    let mut d = [Device::new(&s.url, &session)];
    d[0].open(&channel.id);
    rest(&mut d, 0.5);
    assert!(d[0].all(&format!("message {mark}")).len() == 1 && d[0].all(&format!("# Room {mark}")).len() == 1);
    d[0].app.draft = format!("draft {mark}");
    let saved = || first.c.drafts(&team).unwrap().iter().any(|x| x.channel == channel.id && x.copy.text == format!("draft {mark}"));
    until(&mut d, "draft on the server", |_| saved());
    d[0].app.draft.push_str(" and more"); // not sent yet

    d[0].app.sign_out();
    let start = Instant::now();
    while session.me().is_ok() {
        assert!(start.elapsed().as_secs() < 30, "the session was not ended");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(refused(session.me(), "401") && first.c.me().is_ok(), "that session, and no other");
    let clean = |d: &mut Device| {
        let app = &d.app;
        assert!(app.draft.is_empty() && app.drafts.others.is_empty() && app.panel.drafts.is_empty() && app.posts.iter().all(|p| p.channel_id != channel.id));
        assert!(app.channels.iter().all(|c| c.id != channel.id));
        let seen: Vec<String> = d.texts().into_iter().filter(|t| t.contains(&mark)).collect();
        assert!(seen.is_empty(), "{seen:?}");
    };
    rest(&mut d, 1.0);
    assert!(!d[0].app.logged_in && d[0].app.me.is_none() && d[0].app.names.is_empty() && d[0].app.status.is_empty(), "{}", d[0].app.status);
    clean(&mut d[0]);

    d[0].log_in(&s.url, &second.name, &second.password);
    assert_eq!(d[0].app.my_id(), second.id);
    let own = second.c.channels(&team).unwrap().into_iter().find(|c| c.name == "off-topic").expect("a channel").id;
    d[0].open(&own);
    rest(&mut d, 3.0);
    clean(&mut d[0]);
    assert!(second.c.drafts(&team).unwrap().is_empty(), "a draft went to the wrong account");
    assert!(saved(), "signing out deletes no draft of the account");

    // and the first one finds its draft again
    d[0].app.sign_out();
    rest(&mut d, 0.5);
    d[0].log_in(&s.url, &first.name, &first.password);
    d[0].open(&channel.id);
    until(&mut d, "the draft again", |d| d[0].app.draft == format!("draft {mark}"));
}
