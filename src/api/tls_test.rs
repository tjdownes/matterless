// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Bad certificates are refused by the clients the app really uses, against a server on this computer. The certificates are made here, for
//! an hour: no key is checked in and nothing expires. (`certificates_are_verified_against_the_os_store` does the same on the internet.)

use aws_lc_rs::{rand::SystemRandom, signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair}};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, ClientConnection, ServerConfig, ServerConnection};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

/// One DER value: tag, length, content.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let [high, low] = u16::try_from(body.len()).unwrap().to_be_bytes();
    let len = match body.len() {
        0..128 => vec![low],
        128..256 => vec![0x81, low],
        _ => vec![0x82, high, low],
    };
    [vec![tag], len, body].concat()
}

const SEQ: u8 = 0x30;
const ECDSA_SHA256: &[u8] = b"\x06\x08\x2a\x86\x48\xce\x3d\x04\x03\x02";
const P256_KEY: &[u8] = b"\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07";
const BASIC_CONSTRAINTS: &[u8] = b"\x06\x03\x55\x1d\x13\x01\x01\xff"; // critical
const ALT_NAME: &[u8] = b"\x06\x03\x55\x1d\x11";
const FOR_SERVERS: &[u8] = b"\x30\x13\x06\x03\x55\x1d\x25\x04\x0c\x30\x0a\x06\x08\x2b\x06\x01\x05\x05\x07\x03\x01"; // extended key usage

struct Key(Vec<u8>, EcdsaKeyPair);

fn key() -> Key {
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new()).unwrap();
    Key(pkcs8.as_ref().to_vec(), EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref()).unwrap())
}

/// A certificate of `key`, issued by `issuer` with its key; for the server `host`, or for an authority.
fn cert(name: &str, key: &Key, issuer: &str, signer: &Key, host: Option<&str>) -> CertificateDer<'static> {
    let called = |n: &str| der(SEQ, &[&der(0x31, &[&der(SEQ, &[b"\x06\x03\x55\x04\x03", &der(0x0c, &[n.as_bytes()])])])]);
    let time = |hours: i64| der(0x17, &[(jiff::Timestamp::now() + jiff::SignedDuration::from_hours(hours)).strftime("%y%m%d%H%M%SZ").to_string().as_bytes()]);
    let extensions = match host {
        Some(h) => [der(SEQ, &[ALT_NAME, &der(0x04, &[&der(SEQ, &[&der(0x82, &[h.as_bytes()])])])]), FOR_SERVERS.to_vec()].concat(),
        None => der(SEQ, &[BASIC_CONSTRAINTS, &der(0x04, &[b"\x30\x03\x01\x01\xff"])]),
    };
    let algorithm = der(SEQ, &[ECDSA_SHA256]);
    let body = der(SEQ, &[
        b"\xa0\x03\x02\x01\x02", // version 3
        &der(0x02, &[&[1 + u8::from(host.is_some())]]),
        &algorithm,
        &called(issuer),
        &der(SEQ, &[&time(-1), &time(1)]),
        &called(name),
        &der(SEQ, &[P256_KEY, &der(0x03, &[&[0], key.1.public_key().as_ref()])]),
        &der(0xa3, &[&der(SEQ, &[&extensions])]),
    ]);
    let signed = signer.1.sign(&SystemRandom::new(), &body).unwrap();
    der(SEQ, &[&body, &algorithm, &der(0x03, &[&[0], signed.as_ref()])]).into()
}

/// Serve one connection with `chain`; the thread returns what a client sent through the finished handshake.
fn serve(chain: &[CertificateDer<'static>], key: &Key) -> (u16, std::thread::JoinHandle<Vec<u8>>) {
    let provider = CryptoProvider::get_default().unwrap().clone();
    let mut config = ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(chain.to_vec(), PrivateKeyDer::Pkcs8(key.0.clone().into())).unwrap();
    // no session tickets: a client that leaves without reading them resets the connection, and Windows then discards what it had sent
    config.send_tls13_tickets = 0;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let thread = std::thread::spawn(move || {
        let (mut tcp, _) = l.accept().unwrap();
        let mut tls = ServerConnection::new(Arc::new(config)).unwrap();
        let mut got = vec![0; 1024];
        let n = rustls::Stream::new(&mut tls, &mut tcp).read(&mut got).unwrap_or(0);
        got.truncate(n);
        got
    });
    (port, thread)
}

/// Say hello as a client of `localhost` with `config`.
fn hello(config: Arc<ClientConfig>, port: u16) -> Result<(), String> {
    let mut tls = ClientConnection::new(config, ServerName::try_from("localhost").unwrap()).unwrap();
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    rustls::Stream::new(&mut tls, &mut tcp).write_all(b"secret").map_err(|e| e.to_string())
}

#[test]
fn self_signed_and_wrong_host_certificates_are_refused() {
    let live = super::ws_tls().unwrap(); // (also installs the crypto provider)
    let (own, ca, server) = (key(), key(), key());
    let self_signed = vec![cert("localhost", &own, "localhost", &own, Some("localhost"))];
    let root = cert("matterless test CA", &ca, "matterless test CA", &ca, None);
    let chain = |host| vec![cert(host, &server, "matterless test CA", &ca, Some(host)), root.clone()];
    let wrong_host = chain("elsewhere.test");

    // the certificates are good ones: with the authority trusted, the same verifier accepts the right host and refuses only the other
    let provider = CryptoProvider::get_default().unwrap().clone();
    let verifier = rustls_platform_verifier::Verifier::new_with_extra_roots([root.clone()], provider.clone()).unwrap();
    let trusting = Arc::new(ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().dangerous().with_custom_certificate_verifier(Arc::new(verifier)).with_no_client_auth());
    let (port, got) = serve(&chain("localhost"), &server);
    assert_eq!(hello(trusting.clone(), port), Ok(()));
    assert_eq!(got.join().unwrap(), b"secret");
    let (port, got) = serve(&wrong_host, &server);
    let e = hello(trusting, port).unwrap_err();
    assert!(e.contains("NotValidForName") || e.contains("not valid for name"), "{e}"); // (the wording differs per system)
    assert!(got.join().unwrap().is_empty());

    // and the app's own clients refuse both, before they send a byte of a request
    for (what, chain, key) in [("self-signed", &self_signed, &own), ("wrong host", &wrong_host, &server)] {
        type Client<'a> = (&'a str, &'a dyn Fn(u16) -> Result<(), String>);
        let get = |a: ureq::Agent, port| a.get(format!("https://localhost:{port}/")).call().map(drop).map_err(|e| e.to_string());
        let clients: [Client; 3] = [
            ("live connection", &|port| hello(live.clone(), port)),
            ("requests", &|port| get(super::agent("https://localhost", Default::default(), None), port)),
            ("updates", &|port| get(crate::update::agent(std::time::Duration::from_secs(10)), port)),
        ];
        for (client, connect) in clients {
            let (port, got) = serve(chain, key);
            let e = connect(port).expect_err(what);
            assert!(e.contains("invalid peer certificate"), "{client}, {what}: {e}");
            assert!(got.join().unwrap().is_empty(), "{client}, {what}: something was sent");
        }
    }
}
