use super::{emit, Channel, Engine};
use anyhow::{ensure, Result};
use serde_json::json;
use std::{
    collections::HashMap,
    net::{SocketAddr, TcpStream},
    sync::mpsc::{Receiver, RecvTimeoutError},
    sync::{Arc, Mutex},
    time::Duration,
};

fn name(bytes: &[u8]) -> Result<&str> {
    let value = std::str::from_utf8(bytes)?;
    ensure!(
        !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control),
        "Invalid device name"
    );
    Ok(value)
}

impl Engine {
    // Local forgetting restarts the helper with a persisted queue. Retry only
    // after discovery, without blocking normal sends or the discovery thread.
    pub fn sync_removals(
        &self,
        requests: Receiver<(String, String, SocketAddr)>,
        pending: Arc<Mutex<HashMap<String, String>>>,
    ) {
        for (id, token, addr) in requests {
            if !pending.lock().unwrap().contains_key(&id) {
                continue;
            }
            if self.notify_removal(&id, &token, addr).is_ok() {
                emit(json!({"type":"delivered","id":id,"token":token}));
                let mut queue = pending.lock().unwrap();
                queue.remove(&id);
                if queue.is_empty() {
                    break;
                }
            }
        }
    }

    fn notify_removal(&self, id: &str, token: &str, addr: SocketAddr) -> Result<()> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        let mut link = Channel::connect(stream, &self.key, true)?;
        ensure!(link.peer == id, "Device identity changed");
        link.send(format!("unpair:{token}").as_bytes())?;
        ensure!(link.read(&mut [0; 32])? == b"removed", "Not confirmed");
        Ok(())
    }

    pub fn revoke(&self, link: &mut Channel, token: &[u8], ack: Receiver<bool>) -> Result<()> {
        let token = std::str::from_utf8(token)?;
        // A repeated or stale request is already satisfied. Only the authenticated
        // peer can revoke itself; no device ID is accepted from the wire.
        if self
            .trusted
            .lock()
            .unwrap()
            .get(&link.peer)
            .map(String::as_str)
            == Some(token)
        {
            emit(json!({"type":"revoke","id":link.peer,"token":token}));
            ensure!(
                ack.recv_timeout(Duration::from_secs(5))?,
                "pair_save_failed"
            );
            self.trusted.lock().unwrap().remove(&link.peer);
            emit(json!({"type":"unpaired","id":link.peer}));
        }
        link.send(b"removed")
    }

    fn store(&self, link: &Channel, name: &str, ack: &Receiver<bool>) -> Result<()> {
        emit(json!({"type":"store","id":link.peer,"name":name,"token":link.token}));
        ensure!(
            ack.recv_timeout(Duration::from_secs(5))?,
            "pair_save_failed"
        );
        self.trusted
            .lock()
            .unwrap()
            .insert(link.peer.clone(), link.token.clone());
        emit(json!({"type":"paired","id":link.peer,"name":name}));
        Ok(())
    }

    pub fn request(&self, link: &mut Channel, ack: Receiver<bool>) -> Result<()> {
        link.send(format!("pair:{}", self.config.name).as_bytes())?;
        let mut buf = [0; 256];
        let reply = link.read(&mut buf)?;
        let peer = name(
            reply
                .strip_prefix(b"pair:")
                .ok_or_else(|| anyhow::anyhow!("pair_incompatible"))?,
        )?;
        emit(
            json!({"type":"pairing","incoming":false,"id":link.peer,"name":peer,"token":link.token}),
        );
        for _ in 0..65 {
            match link.read(&mut [0; 32])? {
                b"wait" => continue,
                b"confirm" => link.send(b"confirm")?,
                b"accept" => return self.store(link, peer, &ack),
                b"reject" => anyhow::bail!("pair_rejected"),
                b"timeout" => anyhow::bail!("pair_timeout"),
                _ => anyhow::bail!("pair_save_failed"),
            }
        }
        anyhow::bail!("pair_timeout")
    }

    pub fn respond(
        &self,
        link: &mut Channel,
        bytes: &[u8],
        answers: Receiver<(String, bool)>,
        ack: Receiver<bool>,
    ) -> Result<()> {
        let peer = name(bytes)?;
        link.send(format!("pair:{}", self.config.name).as_bytes())?;
        emit(
            json!({"type":"pairing","incoming":true,"id":link.peer,"name":peer,"token":link.token}),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while std::time::Instant::now() < deadline {
            match answers.recv_timeout(Duration::from_secs(1)) {
                Ok((token, _)) if token != link.token => continue,
                Ok((_, false)) => return link.send(b"reject"),
                Ok((_, true)) => {
                    // A canceled request may still be visible until the next heartbeat.
                    link.send(b"confirm")?;
                    ensure!(link.read(&mut [0; 32])? == b"confirm", "pair_timeout");
                    self.store(link, peer, &ack).inspect_err(|_| {
                        let _ = link.send(b"failed");
                    })?;
                    return link.send(b"accept");
                }
                Err(RecvTimeoutError::Timeout) => link.send(b"wait")?,
                Err(_) => break,
            }
        }
        link.send(b"timeout")
    }
}
