mod channel;
mod pair;
mod transfer;
use anyhow::{ensure, Result};
use channel::Channel;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    io::{self, BufRead},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const PORT: u16 = 43862;
#[derive(Deserialize)]
struct Config {
    name: String,
    dir: PathBuf,
    trusted: HashMap<String, String>,
    #[serde(default)]
    sessions: HashMap<String, String>,
    #[serde(default)]
    pending: HashMap<String, String>,
}
#[derive(Serialize, Deserialize)]
struct Beacon {
    #[serde(default)]
    unpair: bool,
    trayclip_v1: String,
    name: String,
    port: u16,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Command {
    Pair {
        peer: String,
    },
    Respond {
        token: String,
        accept: bool,
    },
    Send {
        peer: String,
        paths: Vec<PathBuf>,
        text: Option<String>,
        image: bool,
    },
    Cancel,
    Ack {
        ok: bool,
    },
    Stop,
}
struct Active {
    answers: mpsc::Sender<(String, bool)>,
    socket: TcpStream,
    ack: mpsc::Sender<bool>,
}
struct Engine {
    trusted: Mutex<HashMap<String, String>>,
    key: Vec<u8>,
    config: Config,
    peers: Mutex<HashMap<String, (SocketAddr, Instant)>>,
    active: Mutex<Option<Active>>,
}
fn emit(value: serde_json::Value) {
    println!("{value}")
}
fn error(e: impl std::fmt::Display) {
    emit(json!({"type":"error","message":e.to_string()}))
}

fn discover(
    engine: Arc<Engine>,
    id: String,
    port: u16,
    local: Ipv4Addr,
    target: SocketAddr,
    pending: HashMap<String, String>,
) -> Result<()> {
    let socket = UdpSocket::bind((local, if local.is_loopback() { 0 } else { PORT }))?;
    let udp = socket.local_addr()?.port();
    let beacon = serde_json::to_vec(&Beacon {
        unpair: true,
        trayclip_v1: id.clone(),
        name: engine.config.name.clone(),
        port,
    })?;
    let tx = UdpSocket::bind((local, 0))?;
    tx.set_broadcast(true)?;
    thread::spawn(move || loop {
        let _ = tx.send_to(&beacon, target);
        thread::sleep(Duration::from_secs(2));
    });
    let (removals, requests) = mpsc::sync_channel(8);
    let pending = Arc::new(Mutex::new(pending));
    if !pending.lock().unwrap().is_empty() {
        let queue = pending.clone();
        let worker = engine.clone();
        thread::spawn(move || worker.sync_removals(requests, queue));
    }
    emit(json!({"type":"ready","id":id,"udp":udp,"port":port}));
    thread::spawn(move || {
        let mut buf = [0; 1024];
        loop {
            let (size, mut addr) = match socket.recv_from(&mut buf) {
                Ok(packet) => packet,
                Err(_) => {
                    thread::sleep(Duration::from_millis(200));
                    continue;
                }
            };
            if !local_network(addr) {
                continue;
            }
            let Ok(Beacon {
                unpair,
                trayclip_v1: peer,
                name,
                port,
            }) = serde_json::from_slice(&buf[..size])
            else {
                continue;
            };
            if peer == id
                || peer.len() != 64
                || !peer.bytes().all(|b| b.is_ascii_hexdigit())
                || port < 1024
                || name.trim().is_empty()
                || name.len() > 128
                || name.chars().any(char::is_control)
            {
                continue;
            }
            let mut peers = engine.peers.lock().unwrap();
            peers.retain(|_, (_, time)| time.elapsed().as_secs() < 8);
            if peers.len() >= 128 && !peers.contains_key(&peer) {
                continue;
            }
            addr.set_port(port);
            if peers
                .get(&peer)
                .is_some_and(|(_, time)| time.elapsed().as_secs() < 1)
            {
                continue;
            }
            peers.insert(peer.clone(), (addr, Instant::now()));
            drop(peers);
            if unpair {
                let mut pending = pending.lock().unwrap();
                if let Some(token) = pending.get(&peer) {
                    if engine.trusted.lock().unwrap().contains_key(&peer) {
                        pending.remove(&peer);
                    } else {
                        let _ = removals.try_send((peer.clone(), token.clone(), addr));
                    }
                }
            }
            emit(json!({"type":"peer","id":peer,"name":name}));
        }
    });
    Ok(())
}

impl Engine {
    fn start(self: &Arc<Self>, socket: TcpStream, cmd: Option<Command>) -> Result<()> {
        let mut active = self.active.lock().unwrap();
        ensure!(active.is_none(), "Busy");
        let (ack, rx) = mpsc::channel();
        let (answers, replies) = mpsc::channel();
        *active = Some(Active {
            answers,
            socket: socket.try_clone()?,
            ack,
        });
        let engine = self.clone();
        thread::spawn(move || {
            let result = (|| -> Result<()> {
                let mut link = Channel::connect(socket, &engine.key, cmd.is_some())?;
                if let Some(Command::Pair { peer }) = cmd {
                    ensure!(peer == link.peer, "Device identity changed");
                    engine.request(&mut link, rx)
                } else if let Some(Command::Send {
                    peer,
                    paths,
                    text,
                    image,
                }) = cmd
                {
                    ensure!(peer == link.peer, "Device identity changed");
                    transfer::send(&mut link, paths, text, image)
                } else {
                    let mut buf = [0; 2048];
                    let first = link.read(&mut buf)?;
                    if let Some(name) = first.strip_prefix(b"pair:") {
                        return engine.respond(&mut link, name, replies, rx);
                    }
                    if let Some(token) = first.strip_prefix(b"unpair:") {
                        return engine.revoke(&mut link, token, rx);
                    }
                    if !engine.trusted.lock().unwrap().contains_key(&link.peer) {
                        link.send(b"unpaired")?;
                        anyhow::bail!("Unpaired device");
                    }
                    transfer::receive(&mut link, &engine.config.dir, rx, first)
                }
            })();
            let mut active = engine.active.lock().unwrap();
            if let Err(e) = result {
                error(e)
            }
            *active = None;
            emit(json!({"type":"idle"}));
        });
        Ok(())
    }
    fn send(self: &Arc<Self>, cmd: Command) -> Result<()> {
        let peer = match &cmd {
            Command::Pair { peer } => peer,
            Command::Send { peer, .. } => {
                ensure!(
                    self.trusted.lock().unwrap().contains_key(peer),
                    "Unpaired device"
                );
                peer
            }
            _ => unreachable!(),
        };
        let (addr, time) = self
            .peers
            .lock()
            .unwrap()
            .get(peer)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Offline"))?;
        ensure!(time.elapsed().as_secs() < 8, "Offline");
        self.start(
            TcpStream::connect_timeout(&addr, Duration::from_secs(4))?,
            Some(cmd),
        )
    }
}
fn local_network(addr: SocketAddr) -> bool {
    matches!(addr.ip(), std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() || ip.is_loopback())
}
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--self-test") {
        return Ok(());
    }
    let mut lines = io::stdin().lock().lines();
    let mut config: Config = serde_json::from_str(
        &lines
            .next()
            .ok_or_else(|| anyhow::anyhow!("Missing config"))??,
    )?;
    let (key, id) = channel::identity()?;
    let pending = std::mem::take(&mut config.pending);
    // Only the main app needs display names. The helper tracks pairing generations.
    let mut trusted = std::mem::take(&mut config.trusted);
    for (id, value) in &mut trusted {
        *value = config.sessions.remove(id).unwrap_or_default();
    }
    let engine = Arc::new(Engine {
        trusted: Mutex::new(trusted),
        key,
        config,
        peers: Mutex::default(),
        active: Mutex::default(),
    });
    let (local, target) = if cfg!(debug_assertions)
        && std::env::args().nth(1).as_deref() == Some("--loopback-test")
    {
        (Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST)
    } else {
        (Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST)
    };
    let listener = TcpListener::bind((local, 0))?;
    discover(
        engine.clone(),
        id,
        listener.local_addr()?.port(),
        local,
        (target, PORT).into(),
        pending,
    )?;
    let server = engine.clone();
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            if socket.peer_addr().is_ok_and(local_network) {
                let _ = server.start(socket, None);
            }
        }
    });
    for line in lines {
        match serde_json::from_str(&line?)? {
            Command::Stop => break,
            Command::Respond { token, accept } => {
                if let Some(job) = engine.active.lock().unwrap().as_ref() {
                    let _ = job.answers.send((token, accept));
                }
            }
            Command::Cancel => {
                if let Some(job) = engine.active.lock().unwrap().as_ref() {
                    let _ = job.socket.shutdown(Shutdown::Both);
                }
            }
            Command::Ack { ok } => {
                if let Some(job) = engine.active.lock().unwrap().as_ref() {
                    let _ = job.ack.send(ok);
                }
            }
            cmd => {
                if let Err(e) = engine.send(cmd) {
                    error(e)
                }
            }
        }
    }
    if let Some(job) = engine.active.lock().unwrap().as_ref() {
        let _ = job.socket.shutdown(Shutdown::Both);
        let _ = job.ack.send(false);
    }
    for _ in 0..100 {
        if engine.active.lock().unwrap().is_none() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
