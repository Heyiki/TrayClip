use super::{emit, Channel, Engine};
use anyhow::{ensure, Result};
use serde_json::json;
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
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
    fn store(&self, link: &Channel, name: &str, ack: &Receiver<bool>) -> Result<()> {
        emit(json!({"type":"store","id":link.peer,"name":name}));
        ensure!(
            ack.recv_timeout(Duration::from_secs(5))?,
            "pair_save_failed"
        );
        self.trusted
            .lock()
            .unwrap()
            .insert(link.peer.clone(), name.into());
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
