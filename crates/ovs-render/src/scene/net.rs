//! The scene network rule (motion graphics 2, goal 5): scenes may reach the internet, never OVS itself or the local
//! network. The render's Chrome sends all its traffic to [`start_proxy`], a small proxy on 127.0.0.1 that only opens
//! tunnels (`CONNECT`: https and wss) to public addresses it resolved itself, so a public-looking name that resolves to
//! a private address (DNS rebinding) is refused like the literal address. Plain http through the proxy is refused.
//! A host that takes the connection but never answers is dropped after a while instead of holding a frame forever.
use futures::future::BoxFuture;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// Whether an address belongs to this machine, the local network, or a range that is not the public internet.
pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return private_v4(v4);
            }
            let s = v6.segments();
            let embedded = |hi: u16, lo: u16| {
                Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8)
            };
            // IPv4-compatible (::a.b.c.d, which includes :: and ::1), NAT64 (64:ff9b::/96), 6to4 (2002::/16).
            if s[..6] == [0; 6] || (s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0; 4]) {
                return v6.is_loopback() || v6.is_unspecified() || private_v4(embedded(s[6], s[7]));
            }
            if s[0] == 0x2002 {
                return private_v4(embedded(s[1], s[2]));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] & 0xffc0) == 0xfec0 // site-local
                || (s[0] & 0xff00) == 0xff00 // multicast
        }
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0 // "this network"
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // shared address space (carrier NAT)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking
        || o[0] >= 240 // reserved
}

/// Whether a host (as written in a URL; IPv6 may be in brackets) is local: `localhost` names, a bare name (`router`),
/// local-only suffixes, a private literal address, or a name that resolved (`resolved`) to any private address.
pub fn is_private_host(host: &str, resolved: &[IpAddr]) -> bool {
    let h = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if let Ok(ip) = h.parse::<IpAddr>() {
        return is_private_ip(ip);
    }
    h.is_empty()
        || h == "localhost"
        || !h.contains('.')
        || [".localhost", ".local", ".lan", ".internal", ".home.arpa"]
            .iter()
            .any(|s| h.ends_with(s))
        || resolved.iter().any(|ip| is_private_ip(*ip))
}

/// Looks a host name up (the default is the system resolver).
pub type Resolver =
    Arc<dyn Fn(String, u16) -> BoxFuture<'static, io::Result<Vec<SocketAddr>>> + Send + Sync>;

pub struct ProxyOptions {
    /// `None`: the system resolver.
    pub resolver: Option<Resolver>,
    /// Exact addresses allowed even though they are private: only the effect pump's own loopback listener
    /// (`effects::Transport`, given to `SceneBrowser::launch_with_allow`), and tests. Chrome blocks a page's own
    /// connection to loopback (Local Network Access), so the pump's frames come through here too, with big buffers.
    pub allow: Vec<SocketAddr>,
    /// How long looking a name up may take, and then connecting.
    pub connect_timeout: Duration,
    /// How long a tunnel may wait for the host's first byte.
    pub first_byte_timeout: Duration,
}

impl Default for ProxyOptions {
    fn default() -> Self {
        ProxyOptions {
            resolver: None,
            allow: Vec::new(),
            connect_timeout: Duration::from_secs(15),
            first_byte_timeout: Duration::from_secs(20),
        }
    }
}

/// A running proxy; it stops when dropped.
pub struct NetProxy {
    port: u16,
    task: JoinHandle<()>,
}

impl NetProxy {
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for NetProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Starts the scene proxy on 127.0.0.1 (a free port).
pub async fn start_proxy(opts: ProxyOptions) -> io::Result<NetProxy> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let opts = Arc::new(opts);
    let task = tokio::spawn(async move {
        // The connections belong to this task: when it is aborted (the proxy dropped), they close with it.
        let mut open = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((client, _)) = accepted else { continue };
                    let o = opts.clone();
                    open.spawn(async move {
                        let _ = serve(client, &o).await;
                    });
                }
                Some(_) = open.join_next(), if !open.is_empty() => {}
            }
        }
    });
    Ok(NetProxy { port, task })
}

const MAX_HEAD: usize = 16 * 1024;

async fn answer(client: &mut TcpStream, status: &str) -> io::Result<()> {
    client
        .write_all(
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
}

/// The request head (up to the blank line) and any bytes read after it.
async fn read_head(client: &mut TcpStream) -> io::Result<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Ok((String::from_utf8_lossy(&buf).into_owned(), rest));
        }
        if buf.len() > MAX_HEAD {
            return Err(io::Error::other("request head too long"));
        }
        let n = client.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// `host:port` or `[v6]:port` → (host without brackets, port).
fn split_target(target: &str) -> Option<(String, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let port = port.parse().ok()?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (!host.is_empty()).then(|| (host.to_string(), port))
}

async fn serve(mut client: TcpStream, o: &ProxyOptions) -> io::Result<()> {
    let (head, rest) = tokio::time::timeout(Duration::from_secs(10), read_head(&mut client))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    let mut words = head.lines().next().unwrap_or_default().split_whitespace();
    let (method, target) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    // Only tunnels (https, wss): plain http would let the page reach whatever the proxy can.
    let Some((host, port)) = method
        .eq_ignore_ascii_case("CONNECT")
        .then(|| split_target(target))
        .flatten()
    else {
        return answer(&mut client, "403 Forbidden").await;
    };
    let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => {
            if is_private_host(&host, &[]) {
                return answer(&mut client, "403 Forbidden").await;
            }
            let look = async {
                match &o.resolver {
                    Some(r) => r(host.clone(), port).await,
                    None => tokio::net::lookup_host((host.as_str(), port))
                        .await
                        .map(|a| a.collect()),
                }
            };
            match tokio::time::timeout(o.connect_timeout, look).await {
                Err(_) => return answer(&mut client, "504 Gateway Timeout").await,
                Ok(Ok(a)) if !a.is_empty() => a,
                _ => return answer(&mut client, "502 Bad Gateway").await,
            }
        }
    };
    let allowed = |a: &SocketAddr| o.allow.contains(a) || !is_private_ip(a.ip());
    if !addrs.iter().all(allowed) {
        return answer(&mut client, "403 Forbidden").await;
    }
    let mut server = None;
    for a in &addrs {
        if let Ok(Ok(s)) = tokio::time::timeout(o.connect_timeout, TcpStream::connect(a)).await {
            server = Some(s);
            break;
        }
    }
    let Some(mut server) = server else {
        return answer(&mut client, "504 Gateway Timeout").await;
    };
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    if !rest.is_empty() {
        server.write_all(&rest).await?;
    }
    // The effect pump's frames (8 MB at 1080p) move in big reads: measured faster than tokio's 8 KiB copies.
    let buffer = if addrs.iter().any(|a| o.allow.contains(a)) {
        PUMP_BUFFER
    } else {
        16 * 1024
    };
    tunnel(client, server, o.first_byte_timeout, buffer).await
}

/// The copy buffer of a tunnel to an allowed loopback address (the effect pump's listener), each way.
const PUMP_BUFFER: usize = 1 << 20;

async fn tunnel(
    client: TcpStream,
    server: TcpStream,
    first_byte: Duration,
    buffer: usize,
) -> io::Result<()> {
    let (cr, mut cw) = client.into_split();
    let (mut sr, mut sw) = server.into_split();
    let up = tokio::spawn(async move {
        let mut cr = tokio::io::BufReader::with_capacity(buffer, cr);
        let _ = tokio::io::copy_buf(&mut cr, &mut sw).await;
        let _ = sw.shutdown().await;
    });
    let down = async {
        let mut buf = vec![0u8; 16 * 1024];
        let n = tokio::time::timeout(first_byte, sr.read(&mut buf))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        if n == 0 {
            return Ok(());
        }
        cw.write_all(&buf[..n]).await?;
        let mut sr = tokio::io::BufReader::with_capacity(buffer, sr);
        tokio::io::copy_buf(&mut sr, &mut cw).await.map(|_| ())
    };
    let r = down.await;
    up.abort();
    r
}
