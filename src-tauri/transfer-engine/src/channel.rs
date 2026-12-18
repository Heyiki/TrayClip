use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use snow::{Builder, TransportState};
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

const SUITE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
pub fn fingerprint(public: &[u8]) -> String {
    format!("{:x}", Sha256::digest(public))
}

pub fn identity() -> Result<(Vec<u8>, String)> {
    let path = std::path::Path::new("identity");
    if !path.exists() {
        let key = Builder::new(SUITE.parse()?).generate_keypair()?;
        let mut tmp = tempfile::NamedTempFile::new_in(".")?;
        tmp.write_all(&key.private)?;
        tmp.write_all(&key.public)?;
        tmp.persist_noclobber(path)?;
    }
    let bytes = std::fs::read(path)?;
    ensure!(bytes.len() == 64, "Invalid identity");
    Ok((bytes[..32].to_vec(), fingerprint(&bytes[32..])))
}

fn write_frame(socket: &mut TcpStream, data: &[u8]) -> Result<()> {
    socket.write_all(&u16::try_from(data.len())?.to_be_bytes())?;
    socket.write_all(data)?;
    Ok(())
}
fn read_frame<'a>(socket: &mut TcpStream, buf: &'a mut [u8]) -> Result<&'a [u8]> {
    let mut size = [0; 2];
    socket.read_exact(&mut size)?;
    let frame = &mut buf[..u16::from_be_bytes(size) as usize];
    socket.read_exact(frame)?;
    Ok(frame)
}

pub struct Channel {
    socket: TcpStream,
    state: TransportState,
    buf: Vec<u8>,
    pub peer: String,
    pub token: String,
}
impl Channel {
    pub fn connect(mut socket: TcpStream, private: &[u8], sender: bool) -> Result<Self> {
        let timeout = Some(Duration::from_secs(15));
        socket.set_read_timeout(timeout)?;
        socket.set_write_timeout(timeout)?;
        socket.set_nodelay(true)?;
        let builder = Builder::new(SUITE.parse()?)
            .prologue(b"TrayClip transfer v1")?
            .local_private_key(private)?;
        let mut handshake = if sender {
            builder.build_initiator()?
        } else {
            builder.build_responder()?
        };
        let mut buf = vec![0; 65535];
        while !handshake.is_handshake_finished() {
            if handshake.is_my_turn() {
                let n = handshake.write_message(&[], &mut buf)?;
                write_frame(&mut socket, &buf[..n])?;
            } else {
                handshake.read_message(read_frame(&mut socket, &mut buf)?, &mut [])?;
            }
        }
        let peer = fingerprint(handshake.get_remote_static().unwrap());
        let token = fingerprint(handshake.get_handshake_hash());
        Ok(Self {
            token,
            socket,
            state: handshake.into_transport_mode()?,
            buf,
            peer,
        })
    }
    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= 65519, "Frame too large");
        let n = self.state.write_message(data, &mut self.buf)?;
        write_frame(&mut self.socket, &self.buf[..n])
    }
    pub fn read<'a>(&mut self, out: &'a mut [u8]) -> Result<&'a [u8]> {
        let data = read_frame(&mut self.socket, &mut self.buf)?;
        let n = self.state.read_message(data, out)?;
        Ok(&out[..n])
    }
}
