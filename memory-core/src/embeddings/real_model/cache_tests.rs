//! Loopback-only regression tests for cache publication.
use super::{LocalConfig, RealEmbeddingModel, Result, load_artifact};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(15);

// Runs on the blocking pool, as every `load_artifact` loader does.
fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    Ok(fs::read(path)?)
}

struct Server {
    listener: TcpListener,
    url: String,
}

impl Server {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        Self { listener, url }
    }

    // Return the open socket so the test controls when the body ends.
    async fn respond(&self, name: &str, body: &[u8], length: usize) -> TcpStream {
        let (socket, _) = timeout(WAIT, self.listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(line.starts_with(&format!("GET /{name} ")), "{line}");
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        let mut socket = reader.into_inner();
        let header =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        socket.write_all(header.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        socket
    }

    fn fetch(&self, path: PathBuf) -> tokio::task::JoinHandle<Result<Vec<u8>>> {
        let url = self.url.clone();
        tokio::spawn(async move { load_artifact(&url, &path, read_bytes).await })
    }
}

#[tokio::test]
async fn cancel_after_disk_write_then_restart() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("model.onnx");
    let server = Server::new().await;
    let first = server.fetch(target.clone());
    let bytes = vec![42; 128 * 1024];
    let paused = server
        .respond("model.onnx", &bytes[..65_536], bytes.len())
        .await;
    timeout(WAIT, async {
        while !fs::read_dir(dir.path())
            .unwrap()
            // Windows directory entries can report a stale size while the
            // file is still open, so query the file itself.
            .any(|entry| fs::metadata(entry.unwrap().path()).unwrap().len() > 0)
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(!target.exists());
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    drop(paused);
    assert!(!target.exists());

    // A hard process exit may bypass TempPath::drop.
    let abandoned = dir.path().join(".download-orphan");
    fs::write(&abandoned, b"prefix").unwrap();
    let restart = server.fetch(target.clone());
    server.respond("model.onnx", &bytes, bytes.len()).await;
    assert_eq!(restart.await.unwrap().unwrap(), bytes);
    assert_eq!(fs::read(target).unwrap(), bytes);
    assert_eq!(fs::read(abandoned).unwrap(), b"prefix");
}

#[tokio::test]
async fn short_retries_cannot_remove_another_writers_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item");
    let server = Server::new().await;
    let loser = server.fetch(path.clone());
    let paused = server.respond("item", b"prefix", 100).await;
    let winner = server.fetch(path.clone());
    server.respond("item", b"winner", 6).await;
    assert_eq!(winner.await.unwrap().unwrap(), b"winner");
    drop(paused);
    for _ in 0..2 {
        server.respond("item", b"short", 100).await;
        assert_eq!(fs::read(&path).unwrap(), b"winner");
    }
    assert!(loser.await.unwrap().is_err());
    assert_eq!(fs::read(path).unwrap(), b"winner");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn completed_writer_atomically_replaces_previous_file() {
    #[cfg(unix)]
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item");
    let server = Server::new().await;
    let writer = server.fetch(path.clone());
    let mut paused = server.respond("item", b"ne", 3).await;
    fs::write(&path, b"previous").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"previous");
    #[cfg(unix)]
    let mut reader = fs::File::open(&path).unwrap();
    paused.write_all(b"w").await.unwrap();
    writer.await.unwrap().unwrap();
    #[cfg(unix)]
    {
        let mut old = Vec::new();
        reader.read_to_end(&mut old).unwrap();
        assert_eq!(old, b"previous");
    }
    assert_eq!(fs::read(path).unwrap(), b"new");
}

#[tokio::test]
async fn failed_publish_preserves_previous_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item");
    let previous = path.clone();
    let server = Server::new().await;
    let fetch = load_artifact(&server.url, &path, move |staged| {
        // Simulate a competing publish and the staging file disappearing
        // between validation and rename.
        fs::write(previous, b"good")?;
        fs::remove_file(staged)?;
        Ok(())
    });
    let (result, _) = tokio::join!(fetch, server.respond("item", b"new", 3));
    assert!(result.unwrap_err().to_string().contains("Cannot publish"));
    assert_eq!(fs::read(path).unwrap(), b"good");
}

// ONNX IR 8, opset 13. A graph with one float[1] input returned unchanged.
// The input and output share the name x, so no nodes or weights are needed.
const MODEL: &[u8] = b"\x08\x08\x42\x02\x10\x0d\x3a\x25\x12\x01g\
    \x5a\x0f\x0a\x01x\x12\x0a\x0a\x08\x08\x01\x12\x04\x0a\x02\x08\x01\
    \x62\x0f\x0a\x01x\x12\x0a\x0a\x08\x08\x01\x12\x04\x0a\x02\x08\x01";

#[tokio::test]
async fn cold_then_offline_without_config_and_invalid_legacy_entries() {
    let dir = tempfile::tempdir().unwrap();
    let config = LocalConfig::new("org/model", 1);
    let server = Server::new().await;
    let tokenizer = r#"{"version":"1.0","truncation":null,"padding":null,
        "added_tokens":[],"normalizer":null,"pre_tokenizer":null,"post_processor":null,
        "decoder":null,"model":{"type":"WordLevel","vocab":{"[UNK]":0},"unk_token":"[UNK]"}}"#;
    let load = || RealEmbeddingModel::load_from(&config, dir.path(), &server.url);
    let serve = async {
        server.respond("org_model.onnx", MODEL, MODEL.len()).await;
        server
            .respond(
                "org_model_tokenizer.json",
                tokenizer.as_bytes(),
                tokenizer.len(),
            )
            .await;
        server.respond("org_model_config.json", b"{}", 2).await;
    };
    let (result, ()) = tokio::join!(load(), serve);
    drop(result.unwrap());
    let model_path = dir.path().join("org_model.onnx");
    let tokenizer_path = dir.path().join("org_model_tokenizer.json");
    assert_eq!(fs::read(&model_path).unwrap(), MODEL);
    fs::remove_file(dir.path().join("org_model_config.json")).unwrap();
    fs::write(dir.path().join(".download-stale"), b"broken").unwrap();
    let offline = async {
        drop(load().await.unwrap());
        fs::write(&tokenizer_path, b"{").unwrap();
        let err = load().await.err().unwrap();
        assert!(err.to_string().contains("org_model_tokenizer.json"));
        fs::write(&tokenizer_path, tokenizer).unwrap();
        fs::write(&model_path, &MODEL[..10]).unwrap();
        let err = load().await.err().unwrap();
        assert!(err.to_string().contains("org_model.onnx"));
        assert_eq!(fs::read(model_path).unwrap(), &MODEL[..10]);
    };
    tokio::select! {
        _ = server.listener.accept() => panic!("unexpected network request on cache hit"),
        result = timeout(WAIT, offline) => result.unwrap(),
    }
}

#[tokio::test]
async fn validation_failure_never_publishes_or_retries() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::new().await;
    let path = dir.path().join("tokenizer.json");
    let fetch = load_artifact(&server.url, &path, |p| {
        tokenizers::from_file(p).map_err(|error| anyhow::anyhow!("{error}"))
    });
    let (result, _) = tokio::join!(
        timeout(WAIT, fetch),
        server.respond("tokenizer.json", b"{", 1)
    );
    assert!(result.unwrap().is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(windows)]
#[tokio::test]
async fn windows_sharing_violation_keeps_previous_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item");
    let server = Server::new().await;
    let writer = server.fetch(path.clone());
    let mut paused = server.respond("item", b"ne", 3).await;
    fs::write(&path, b"previous").unwrap();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    paused.write_all(b"w").await.unwrap();
    let err = writer.await.unwrap().unwrap_err();
    assert!(err.to_string().contains("Cannot publish"));
    drop(reader);
    assert_eq!(fs::read(path).unwrap(), b"previous");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
