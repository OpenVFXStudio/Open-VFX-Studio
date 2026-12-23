//! Motion graphics 2, goal 5: scenes reach the internet, never OVS itself or the local network. The render's Chrome
//! sends every request through OVS's proxy, which tunnels only to public addresses it resolved itself (so a public
//! name that resolves to a private address is refused too) and gives up on hosts that never answer.
use futures::FutureExt;
use ovs_render::scene::net::{ProxyOptions, Resolver, is_private_host, is_private_ip, start_proxy};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

#[test]
fn private_addresses() {
    for a in [
        "127.0.0.1",
        "127.255.0.9",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "0.0.0.0",
        "100.64.0.1",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:192.168.0.1",
        "64:ff9b::a00:1",
    ] {
        assert!(is_private_ip(ip(a)), "{a} should be private");
    }
    for a in [
        "8.8.8.8",
        "1.1.1.1",
        "172.32.0.1",
        "151.101.1.1",
        "2606:4700::1111",
        "::ffff:8.8.8.8",
    ] {
        assert!(!is_private_ip(ip(a)), "{a} should be public");
    }
}

#[test]
fn private_hosts_by_name_literal_and_what_they_resolve_to() {
    assert!(is_private_host("localhost", &[]));
    assert!(is_private_host("LocalHost.", &[]));
    assert!(is_private_host("api.localhost", &[]));
    assert!(is_private_host("127.0.0.1", &[]));
    assert!(is_private_host("[::1]", &[]));
    assert!(
        is_private_host("router", &[]),
        "a bare name is a local name"
    );
    // DNS rebinding: a public-looking name that resolves to a private address.
    assert!(is_private_host(
        "evil.example.com",
        &[ip("8.8.8.8"), ip("127.0.0.1")]
    ));
    assert!(!is_private_host("fonts.gstatic.com", &[ip("142.250.1.1")]));
    assert!(!is_private_host("8.8.8.8", &[]));
}

/// A loopback listener that counts connections and answers each with `reply` (or never, when `None`).
fn server(reply: Option<&'static [u8]>) -> (SocketAddr, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            h.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                match reply {
                    Some(r) if r == b"ECHO" => {
                        let _ = s.write_all(&buf[..n]);
                    }
                    Some(r) => {
                        let _ = s.write_all(r);
                    }
                    None => std::thread::sleep(Duration::from_secs(30)),
                }
            });
        }
    });
    (addr, hits)
}

fn fake_dns(map: Vec<(&'static str, SocketAddr)>) -> Resolver {
    Arc::new(move |host: String, port: u16| {
        let found: Vec<SocketAddr> = map
            .iter()
            .filter(|(h, _)| *h == host)
            .map(|(_, a)| SocketAddr::new(a.ip(), port))
            .collect();
        async move {
            if found.is_empty() {
                Err(std::io::Error::other("no such host"))
            } else {
                Ok(found)
            }
        }
        .boxed()
    })
}

/// Sends `head` to the proxy and returns the first line of its answer (or "" when it closed without one).
fn ask(proxy: u16, head: &str) -> (String, TcpStream) {
    let mut s = TcpStream::connect(("127.0.0.1", proxy)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    let mut got = Vec::new();
    let mut b = [0u8; 1];
    while !got.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => got.push(b[0]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&got).into_owned();
    (text.lines().next().unwrap_or("").to_string(), s)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_proxy_refuses_the_local_network_by_address_and_by_what_a_name_resolves_to() {
    let (local, hits) = server(Some(b"HTTP/1.1 200 OK\r\n\r\nLOCAL"));
    let p = start_proxy(ProxyOptions {
        resolver: Some(fake_dns(vec![("rebind.example", local)])),
        ..Default::default()
    })
    .await
    .unwrap();
    let port = p.port();
    let lp = local.port();
    let answers = tokio::task::spawn_blocking(move || {
        [
            format!("CONNECT 127.0.0.1:{lp} HTTP/1.1\r\nHost: 127.0.0.1:{lp}\r\n\r\n"),
            format!("CONNECT localhost:{lp} HTTP/1.1\r\n\r\n"),
            format!("CONNECT [::1]:{lp} HTTP/1.1\r\n\r\n"),
            format!("CONNECT rebind.example:{lp} HTTP/1.1\r\n\r\n"),
            format!(
                "GET http://127.0.0.1:{lp}/api/health HTTP/1.1\r\nHost: 127.0.0.1:{lp}\r\n\r\n"
            ),
            "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n".to_string(),
        ]
        .map(|h| ask(port, &h).0)
    })
    .await
    .unwrap();
    for a in &answers {
        assert!(a.starts_with("HTTP/1.1 403"), "{answers:?}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_proxy_tunnels_to_an_allowed_host() {
    let (echo, hits) = server(Some(b"ECHO"));
    let p = start_proxy(ProxyOptions {
        resolver: Some(fake_dns(vec![("cdn.example", echo)])),
        allow: vec![echo],
        ..Default::default()
    })
    .await
    .unwrap();
    let port = p.port();
    let ep = echo.port();
    let got = tokio::task::spawn_blocking(move || {
        let (line, mut s) = ask(port, &format!("CONNECT cdn.example:{ep} HTTP/1.1\r\n\r\n"));
        s.write_all(b"hello").unwrap();
        let mut b = [0u8; 5];
        s.read_exact(&mut b).unwrap();
        (line, b)
    })
    .await
    .unwrap();
    assert!(got.0.starts_with("HTTP/1.1 200"), "{}", got.0);
    assert_eq!(&got.1, b"hello");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

/// Review Focus 2: a host that takes the connection but never answers is dropped, not waited on forever.
#[tokio::test(flavor = "multi_thread")]
async fn the_proxy_gives_up_on_a_host_that_never_answers() {
    let (mute, _) = server(None);
    let p = start_proxy(ProxyOptions {
        allow: vec![mute],
        first_byte_timeout: Duration::from_millis(300),
        ..Default::default()
    })
    .await
    .unwrap();
    let port = p.port();
    let mp = mute.port();
    let (line, waited) = tokio::task::spawn_blocking(move || {
        let (line, mut s) = ask(port, &format!("CONNECT 127.0.0.1:{mp} HTTP/1.1\r\n\r\n"));
        let t = Instant::now();
        s.write_all(b"client hello").unwrap();
        let mut b = [0u8; 16];
        let _ = s.read(&mut b);
        (line, t.elapsed())
    })
    .await
    .unwrap();
    assert!(line.starts_with("HTTP/1.1 200"), "{line}");
    assert!(waited < Duration::from_secs(5), "waited {waited:?}");
}

/// Review minor: stopping the proxy also closes the tunnels it has open (a render's browser can not keep them).
#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_proxy_closes_its_open_tunnels() {
    let (mute, _) = server(None);
    let p = start_proxy(ProxyOptions {
        allow: vec![mute],
        first_byte_timeout: Duration::from_secs(60),
        ..Default::default()
    })
    .await
    .unwrap();
    let port = p.port();
    let mp = mute.port();
    let (line, mut s) = tokio::task::spawn_blocking(move || {
        ask(port, &format!("CONNECT 127.0.0.1:{mp} HTTP/1.1\r\n\r\n"))
    })
    .await
    .unwrap();
    assert!(line.starts_with("HTTP/1.1 200"), "{line}");
    drop(p);
    let closed = tokio::task::spawn_blocking(move || {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut b = [0u8; 16];
        match s.read(&mut b) {
            Ok(0) => true,
            Err(e) => {
                e.kind() == std::io::ErrorKind::ConnectionReset
                    || e.kind() == std::io::ErrorKind::ConnectionAborted
            }
            Ok(_) => false,
        }
    })
    .await
    .unwrap();
    assert!(closed, "the tunnel stayed open after the proxy stopped");
}

/// A name nobody answers for (a network without a way out) is given up on like a host that does not answer.
#[tokio::test(flavor = "multi_thread")]
async fn the_proxy_gives_up_on_a_name_nobody_answers_for() {
    let p = start_proxy(ProxyOptions {
        resolver: Some(Arc::new(|_, _| futures::future::pending().boxed())),
        connect_timeout: Duration::from_millis(300),
        ..Default::default()
    })
    .await
    .unwrap();
    let port = p.port();
    let line = tokio::task::spawn_blocking(move || {
        ask(port, "CONNECT cdn.example:443 HTTP/1.1\r\n\r\n").0
    })
    .await
    .unwrap();
    assert!(line.starts_with("HTTP/1.1 504"), "{line:?}");
}
