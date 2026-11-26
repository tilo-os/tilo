//! Nodes on real sockets: each node runs on its own thread and talks to the others over
//! TCP on localhost, one length-prefixed message per frame. The engine is the same one
//! the simulated network drives; only the transport differs.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, BufWriter, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use resource_log::id::DeviceKey;
use resource_log::node::Node;
use resource_log::sync::Message;

type Job = Box<dyn FnOnce(&mut Node) + Send>;

enum Cmd {
    Message(DeviceKey, Box<Message>),
    Run(Job),
    Stop,
}

/// A node on its own thread, reachable at an address.
pub struct Peer {
    pub key: DeviceKey,
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Peer {
    /// Runs `f` on the node's thread and returns what it returns, then sends what the
    /// node has to send.
    pub fn with<R: Send + 'static>(&self, f: impl FnOnce(&mut Node) -> R + Send + 'static) -> R {
        let (reply, answer) = channel();
        let job: Job = Box::new(move |node| {
            let _ = reply.send(f(node));
        });
        self.tx
            .send(Cmd::Run(job))
            .expect("the node's thread is gone");
        answer.recv().expect("the node's thread dropped the job")
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Connections from one node to the others, opened on first use.
struct Links {
    me: DeviceKey,
    book: Arc<HashMap<DeviceKey, SocketAddr>>,
    open: HashMap<DeviceKey, BufWriter<TcpStream>>,
}

impl Links {
    fn send(&mut self, to: DeviceKey, message: &Message) {
        let bytes = message.bytes();
        if !self.open.contains_key(&to) {
            let Some(addr) = self.book.get(&to) else {
                return;
            };
            let Ok(stream) = TcpStream::connect(addr) else {
                return;
            };
            let _ = stream.set_nodelay(true);
            let mut w = BufWriter::with_capacity(1 << 20, stream);
            if w.write_all(&self.me.0).is_err() {
                return;
            }
            self.open.insert(to, w);
        }
        let Some(w) = self.open.get_mut(&to) else {
            return;
        };
        let len = u32::try_from(bytes.len()).expect("a frame over 4 GiB");
        if w.write_all(&len.to_le_bytes())
            .and_then(|()| w.write_all(&bytes))
            .is_err()
        {
            self.open.remove(&to);
        }
    }

    fn flush(&mut self) {
        self.open.retain(|_, w| w.flush().is_ok());
    }
}

/// Reads frames from one connection into the node's queue.
fn read_frames(stream: TcpStream, tx: &Sender<Cmd>) {
    let mut r = BufReader::with_capacity(1 << 20, stream);
    let mut from = [0_u8; 32];
    if r.read_exact(&mut from).is_err() {
        return;
    }
    let from = DeviceKey(from);
    let mut buf = Vec::new();
    loop {
        let mut len = [0_u8; 4];
        if r.read_exact(&mut len).is_err() {
            return;
        }
        buf.resize(u32::from_le_bytes(len) as usize, 0);
        if r.read_exact(&mut buf).is_err() {
            return;
        }
        let Some(message) = Message::from_bytes(&buf) else {
            return;
        };
        if tx.send(Cmd::Message(from, Box::new(message))).is_err() {
            return;
        }
    }
}

fn run_node(mut node: Node, rx: &Receiver<Cmd>, mut links: Links) {
    while let Ok(cmd) = rx.recv() {
        let mut next = Some(cmd);
        // Take everything queued before sending, so replies go out in one write each.
        while let Some(cmd) = next.take() {
            match cmd {
                Cmd::Message(from, m) => node.handle(from, *m),
                Cmd::Run(job) => job(&mut node),
                Cmd::Stop => return,
            }
            for (to, m) in node.take_outbox() {
                links.send(to, &m);
            }
            next = rx.try_recv().ok();
        }
        links.flush();
    }
}

/// Starts every node on its own thread and socket.
pub fn start(nodes: BTreeMap<DeviceKey, Node>) -> BTreeMap<DeviceKey, Peer> {
    let mut listeners = Vec::new();
    let mut book = HashMap::new();
    for key in nodes.keys() {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        book.insert(*key, l.local_addr().expect("address"));
        listeners.push(l);
    }
    let book = Arc::new(book);
    let mut peers = BTreeMap::new();
    for ((key, node), listener) in nodes.into_iter().zip(listeners) {
        let (tx, rx) = channel();
        let accept_tx = Mutex::new(tx.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let Ok(tx) = accept_tx.lock().map(|t| t.clone()) else {
                    return;
                };
                std::thread::spawn(move || read_frames(stream, &tx));
            }
        });
        let links = Links {
            me: key,
            book: Arc::clone(&book),
            open: HashMap::new(),
        };
        let thread = std::thread::spawn(move || run_node(node, &rx, links));
        peers.insert(
            key,
            Peer {
                key,
                tx,
                thread: Some(thread),
            },
        );
    }
    peers
}

/// Waits until `done` holds, checking every millisecond, up to `limit`.
pub fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> Duration {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < limit, "not done within {limit:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
    started.elapsed()
}
