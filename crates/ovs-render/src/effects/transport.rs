//! The pump's listener (stage 3 Task 7): one WebSocket listener on 127.0.0.1 per render browser, bound before the
//! browser is launched so its exact address can go into the scene proxy's `allow` (the only loopback address an effect
//! page can reach). Each host page gets a one-use random token: the connection whose path is `/<token>` and whose
//! origin is the scene origin is handed to whoever waits for that token ([`Transport::accept_for`]); a token is taken
//! once, and every other connection (a second one with the same token, an unknown token, an effect page, which is an
//! opaque origin) is refused at the handshake.
use crate::scene::SCENE_ORIGIN;
use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

/// One host page's connection.
pub type Socket = WebSocketStream<TcpStream>;

/// The largest message either side may send: an 8K RGBA frame (7680×4320×4 = 133 MB) fits. tungstenite's own
/// default (16 MiB) is less than one 4K frame (33 MB), which Chrome sends as one WebSocket frame.
pub const MAX_FRAME_BYTES: usize = 256 << 20;

/// How long a connection may take to finish its handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// A token waiting for its connection: `tx` until a connection took it, `rx` until someone waits for it.
struct Slot {
    tx: Option<oneshot::Sender<Socket>>,
    rx: Option<oneshot::Receiver<Socket>>,
}

type Slots = Arc<Mutex<HashMap<String, Slot>>>;

/// The pump's listener; it stops (and refuses everything) when dropped.
pub struct Transport {
    addr: SocketAddr,
    slots: Slots,
    refused: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_frame_size(Some(MAX_FRAME_BYTES))
        .max_message_size(Some(MAX_FRAME_BYTES))
}

fn refuse() -> ErrorResponse {
    let mut e = ErrorResponse::new(Some("refused".into()));
    *e.status_mut() = StatusCode::FORBIDDEN;
    e
}

/// 128 random bits from the system, as hex.
fn new_token() -> io::Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl Transport {
    /// Binds the listener on 127.0.0.1 (a free port) and starts taking connections.
    pub async fn bind() -> io::Result<Transport> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let slots: Slots = Arc::default();
        let refused = Arc::new(AtomicUsize::new(0));
        let (s, r) = (slots.clone(), refused.clone());
        let task = tokio::spawn(async move {
            // The handshakes belong to this task: when it is aborted (the transport dropped), they stop with it.
            let mut open = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((tcp, _)) = accepted else {
                            // Out of sockets or handles, say: a moment's rest rather than a busy loop.
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        };
                        let _ = tcp.set_nodelay(true);
                        open.spawn(handshake(tcp, s.clone(), r.clone()));
                    }
                    Some(_) = open.join_next(), if !open.is_empty() => {}
                }
            }
        });
        Ok(Transport {
            addr,
            slots,
            refused,
            task,
        })
    }

    /// The listener's address (what the scene proxy must allow).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// A new one-use token; its connection comes to [`Self::accept_for`].
    pub fn new_token(&self) -> io::Result<String> {
        let token = new_token()?;
        let (tx, rx) = oneshot::channel();
        self.slots.lock().expect("transport slots").insert(
            token.clone(),
            Slot {
                tx: Some(tx),
                rx: Some(rx),
            },
        );
        Ok(token)
    }

    /// The URL a host page connects to with `token`.
    pub fn url(&self, token: &str) -> String {
        format!("ws://{}/{token}", self.addr)
    }

    /// The connection of `token`, once it comes (`None`: the token is unknown, already waited for, or forgotten).
    /// The token is spent either way.
    pub async fn accept_for(&self, token: &str) -> Option<Socket> {
        let rx = {
            let mut slots = self.slots.lock().expect("transport slots");
            let rx = slots.get_mut(token)?.rx.take()?;
            // Nobody else waits for it now; a connection not made yet can still take it (its sender stays).
            if slots.get(token).is_some_and(|s| s.tx.is_none()) {
                slots.remove(token);
            }
            rx
        };
        let socket = rx.await.ok();
        self.forget(token);
        socket
    }

    /// Drops a token: a connection that comes with it later is refused.
    pub fn forget(&self, token: &str) {
        self.slots.lock().expect("transport slots").remove(token);
    }

    /// How many connections were refused so far.
    pub fn refused(&self) -> usize {
        self.refused.load(Ordering::SeqCst)
    }
}

/// One connection: accepted only when its path is a waiting token's and its origin the scene origin (a host page);
/// the token is taken at once, so the same token never opens a second connection.
async fn handshake(tcp: TcpStream, slots: Slots, refused: Arc<AtomicUsize>) {
    let taken: Arc<Mutex<Option<oneshot::Sender<Socket>>>> = Arc::default();
    let t = taken.clone();
    let check = move |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
        let origin = req.headers().get("origin").and_then(|o| o.to_str().ok());
        if origin != Some(SCENE_ORIGIN) {
            return Err(refuse());
        }
        let token = req.uri().path().strip_prefix('/').unwrap_or_default();
        let tx = slots
            .lock()
            .expect("transport slots")
            .get_mut(token)
            .and_then(|s| s.tx.take());
        match tx {
            Some(tx) => {
                *t.lock().expect("taken token") = Some(tx);
                Ok(res)
            }
            None => Err(refuse()),
        }
    };
    let shaken = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        tokio_tungstenite::accept_hdr_async_with_config(tcp, check, Some(ws_config())),
    )
    .await;
    let tx = taken.lock().expect("taken token").take();
    match (shaken, tx) {
        (Ok(Ok(ws)), Some(tx)) => {
            // Nobody waits any more (forgotten, given up): the socket closes here.
            let _ = tx.send(ws);
        }
        _ => {
            refused.fetch_add(1, Ordering::SeqCst);
        }
    }
}
