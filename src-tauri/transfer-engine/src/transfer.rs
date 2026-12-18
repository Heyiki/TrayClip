use crate::{emit, Channel};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::File,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    File,
    Image,
    Text,
}
#[derive(Serialize, Deserialize)]
struct Header {
    kind: Kind,
    name: String,
    size: u64,
}
impl Header {
    fn validate(&self) -> Result<()> {
        let name = &self.name;
        ensure!(
            !name.is_empty()
                && name.len() <= 240
                && !name.starts_with('.')
                && !name.ends_with([' ', '.'])
                && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
                && !name.chars().any(char::is_control),
            "Invalid filename"
        );
        ensure!(
            match self.kind {
                Kind::File => true,
                Kind::Text => self.size <= 1024 * 1024,
                Kind::Image => self.size <= 256 * 1024 * 1024,
            },
            "Clipboard item too large"
        );
        Ok(())
    }
    fn progress(&self, link: &Channel, done: u64, sending: bool, finished: bool) {
        emit(
            json!({"type":if finished {"done"}else{"progress"},"peer":link.peer,"name":self.name,"kind":self.kind,"size":self.size,"done":done,"sending":sending}),
        );
    }
}
fn expect_ok(link: &mut Channel) -> Result<()> {
    match link.read(&mut [0; 32])? {
        b"ok" => Ok(()),
        b"unpaired" => anyhow::bail!("peer_unpaired"),
        b"import_failed" => anyhow::bail!("peer_import_failed"),
        b"save_failed" => anyhow::bail!("peer_save_failed"),
        _ => anyhow::bail!("Receiver rejected item"),
    }
}
pub fn send(
    link: &mut Channel,
    paths: Vec<PathBuf>,
    text: Option<String>,
    image: bool,
) -> Result<()> {
    let mut items: Vec<(Header, Option<PathBuf>)> = Vec::new();
    if let Some(value) = &text {
        items.push((
            Header {
                kind: Kind::Text,
                name: "text".into(),
                size: value.len() as u64,
            },
            None,
        ));
    }
    for path in paths {
        let meta = path.symlink_metadata()?;
        ensure!(meta.is_file(), "Only regular files are supported");
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow::anyhow!("Invalid filename"))?
            .to_owned();
        items.push((
            Header {
                kind: if image { Kind::Image } else { Kind::File },
                name,
                size: meta.len(),
            },
            Some(path),
        ));
    }
    ensure!(
        !items.is_empty() && items.len() <= 256,
        "Select 1–256 items"
    );
    for (header, _) in &items {
        header.validate()?;
    }
    let mut buf = vec![0; 60 * 1024];
    for (header, path) in items {
        let mut input: Box<dyn Read> = match path {
            Some(p) => Box::new(File::open(p)?),
            None => Box::new(Cursor::new(text.as_deref().unwrap().as_bytes())),
        };
        link.send(&serde_json::to_vec(&header)?)?;
        expect_ok(link)?;
        let mut done = 0;
        let mut last = Instant::now();
        header.progress(link, 0, true, false);
        while done < header.size {
            let n = (header.size - done).min(buf.len() as u64) as usize;
            input.read_exact(&mut buf[..n])?;
            link.send(&buf[..n])?;
            done += n as u64;
            if last.elapsed().as_millis() >= 150 {
                header.progress(link, done, true, false);
                last = Instant::now();
            }
        }
        expect_ok(link)?;
        header.progress(link, done, true, true);
    }
    link.send(b"end")
}
fn save(file: NamedTempFile, dir: &Path, name: &str) -> Result<String> {
    let mut temp = file;
    for i in 0..1000 {
        let candidate = if i == 0 {
            name.to_owned()
        } else {
            format!("({i}) {name}")
        };
        match temp.persist_noclobber(dir.join(&candidate)) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => temp = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("Too many duplicate files")
}
pub fn receive(link: &mut Channel, dir: &Path, ack: Receiver<bool>, first: &[u8]) -> Result<()> {
    let mut buf = vec![0; 65535];
    for i in 0..=256 {
        let data = if i == 0 { first } else { link.read(&mut buf)? };
        if data == b"end" {
            return Ok(());
        }
        ensure!(i < 256 && data.len() < 2048, "Invalid batch");
        let mut header: Header = serde_json::from_slice(data)?;
        header.validate()?;
        let staged = if header.kind == Kind::File {
            std::fs::create_dir_all(dir).and_then(|_| NamedTempFile::new_in(dir))
        } else {
            NamedTempFile::new_in(".")
        };
        let mut file = staged.inspect_err(|_| {
            let _ = link.send(b"save_failed");
        })?;
        link.send(b"ok")?;
        let mut done = 0;
        let mut last = Instant::now();
        header.progress(link, 0, false, false);
        while done < header.size {
            let data = link.read(&mut buf)?;
            ensure!(
                !data.is_empty() && data.len() as u64 <= header.size - done,
                "Invalid chunk"
            );
            file.write_all(data)?;
            done += data.len() as u64;
            if last.elapsed().as_millis() >= 150 {
                header.progress(link, done, false, false);
                last = Instant::now();
            }
        }
        file.flush().inspect_err(|_| {
            let _ = link.send(b"save_failed");
        })?;
        if header.kind == Kind::File {
            header.name = save(file, dir, &header.name).inspect_err(|_| {
                let _ = link.send(b"save_failed");
            })?;
        } else {
            emit(
                json!({"type":"clip","peer":link.peer,"kind":header.kind,"path":file.path().file_name().unwrap().to_str().unwrap()}),
            );
            if !matches!(ack.recv_timeout(Duration::from_secs(14)), Ok(true)) {
                link.send(b"import_failed")?;
                anyhow::bail!("Clipboard import failed");
            }
        }
        link.send(b"ok")?;
        header.progress(link, done, false, true);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        net::{TcpListener, TcpStream},
        sync::mpsc,
        thread,
    };
    fn pair() -> (Channel, Channel) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let sender = thread::spawn(move || {
            Channel::connect(TcpStream::connect(addr).unwrap(), &[1; 32], true).unwrap()
        });
        let receiver = Channel::connect(server.accept().unwrap().0, &[2; 32], false).unwrap();
        (sender.join().unwrap(), receiver)
    }
    #[test]
    fn encrypted_batch_preserves_existing_files_and_contents() {
        let (mut tx, mut rx) = pair();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("测试.bin");
        let empty = dir.path().join("empty");
        fs::write(&path, vec![37; 1_000_000]).unwrap();
        fs::write(&empty, []).unwrap();
        let sender = thread::spawn(move || send(&mut tx, vec![path, empty], None, false).unwrap());
        let mut buf = [0; 2048];
        let first = rx.read(&mut buf).unwrap();
        receive(&mut rx, dir.path(), mpsc::channel().1, first).unwrap();
        sender.join().unwrap();
        assert_eq!(
            fs::read(dir.path().join("(1) 测试.bin")).unwrap(),
            vec![37; 1_000_000]
        );
        assert!(dir.path().join("(1) empty").exists());
    }
    #[test]
    fn interrupted_receive_leaves_no_partial_file() {
        let (mut tx, mut rx) = pair();
        let dir = tempfile::tempdir().unwrap();
        let sender = thread::spawn(move || {
            tx.send(br#"{"kind":"file","name":"example","size":200}"#)
                .unwrap();
            expect_ok(&mut tx).unwrap();
            tx.send(b"partial").unwrap();
        });
        let mut buf = [0; 2048];
        let first = rx.read(&mut buf).unwrap();
        assert!(receive(&mut rx, dir.path(), mpsc::channel().1, first).is_err());
        sender.join().unwrap();
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
    #[test]
    fn reject_unsafe_names_and_oversized_text() {
        for name in [
            "..", "../file", "C:\\file", "a:b", "a/b", "/tmp", ".", "a\0b",
        ] {
            assert!(Header {
                kind: Kind::File,
                name: name.into(),
                size: 0
            }
            .validate()
            .is_err());
        }
        assert!(Header {
            kind: Kind::Text,
            name: "text".into(),
            size: 1_048_577
        }
        .validate()
        .is_err());
    }
}
