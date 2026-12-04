//! Stdio-level integration tests for the MCP `completion/complete` method.
//!
//! Drives the shipped `do-memory-mcp-server` binary over stdio using the
//! published 2025-11-25 protocol shapes and validates success payloads against
//! the versioned schema shape (issue #1335).

#![allow(missing_docs)]
#![allow(clippy::expect_used)]

use serde_json::{Value, json};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::time::{Duration, timeout};

const PROTOCOL_VERSION: &str = "2025-11-25";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Locate the shipped `do-memory-mcp-server` binary.
///
/// `cargo test --test <name>` does not build the package's binaries, and the
/// instrumented coverage job redirects `CARGO_TARGET_DIR`, so a hardcoded
/// `target/debug` probe misses. The test executable always lives in
/// `<target>/debug/deps/`, next to the package's binaries, which makes that
/// directory the reliable first candidate.
fn server_binary_path() -> std::path::PathBuf {
    let mut candidates = Vec::new();

    if let Ok(exe) = std::env::current_exe()
        && let Some(debug_dir) = exe.parent().and_then(std::path::Path::parent)
    {
        candidates.push(debug_dir.join("do-memory-mcp-server"));
    }

    // Cargo sets `CARGO_BIN_EXE_<bin name>` for integration tests of the
    // package that declares the bin; the name keeps its dashes.
    for key in [
        "CARGO_BIN_EXE_do-memory-mcp-server",
        "CARGO_BIN_EXE_do_memory_mcp_server",
    ] {
        if let Ok(path) = std::env::var(key) {
            candidates.push(std::path::PathBuf::from(path));
        }
    }

    if let Ok(target_dir) = std::env::var("CARGO_TARGET_DIR") {
        let target_dir = std::path::PathBuf::from(target_dir);
        candidates.push(target_dir.join("debug").join("do-memory-mcp-server"));
        candidates.push(
            target_dir
                .join("debug")
                .join("deps")
                .join("do-memory-mcp-server"),
        );
    }

    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(
        manifest_dir
            .join("..")
            .join("target")
            .join("debug")
            .join("do-memory-mcp-server"),
    );
    candidates.push(
        manifest_dir
            .join("target")
            .join("debug")
            .join("do-memory-mcp-server"),
    );

    candidates
        .into_iter()
        .find(|p| p.exists())
        .expect("do-memory-mcp-server binary not found; build it with `cargo build -p do-memory-mcp --bin do-memory-mcp-server`")
}
struct StdioMcpClient {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
}

impl StdioMcpClient {
    fn spawn() -> Self {
        let mut cmd = tokio::process::Command::new(server_binary_path());
        cmd.env("MEMORY_STORAGE_MODE", "memory")
            .env("MCP_USE_WASM", "false")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("failed to spawn the MCP server binary");
        let stdin = child.stdin.take().expect("server stdin");
        let stdout = BufReader::new(child.stdout.take().expect("server stdout"));
        Self {
            _child: child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let mut line = serde_json::to_string(&request).expect("serialize request");
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .expect("write request");
        self.stdin.flush().await.expect("flush request");

        let response = timeout(REQUEST_TIMEOUT, async {
            loop {
                let mut buf = String::new();
                let n = self
                    .stdout
                    .read_line(&mut buf)
                    .await
                    .expect("read response");
                assert!(n > 0, "server closed stdout before responding");
                let trimmed = buf.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
                    return value;
                }
            }
        })
        .await
        .expect("timed out waiting for a server response");
        assert_eq!(
            response["id"],
            json!(id),
            "response id mismatch: {response}"
        );
        response
    }

    async fn initialize(&mut self) -> Value {
        self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "stdio-test", "version": "1.0.0"}
            }),
        )
        .await
    }

    fn result(response: &Value) -> &Value {
        response.get("result").expect("expected a result payload")
    }

    fn error_code(response: &Value) -> i64 {
        response
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_i64)
            .expect("expected an error code")
    }
}

/// Validate a success `completion` payload against the versioned schema shape.
fn assert_completion_schema_shape(completion: &Value) {
    let values = completion["values"]
        .as_array()
        .expect("values must be an array");
    assert!(
        values.iter().all(Value::is_string),
        "values must be an array of strings"
    );
    assert!(values.len() <= 100, "values must not exceed 100 items");
    if let Some(total) = completion.get("total") {
        assert!(
            total.as_u64().is_some(),
            "total must be a number when present"
        );
    }
    if let Some(has_more) = completion.get("hasMore") {
        assert!(
            has_more.as_bool().is_some(),
            "hasMore must be a boolean when present"
        );
    }
}

#[tokio::test]
async fn initialize_does_not_advertise_completions() {
    let mut client = StdioMcpClient::spawn();
    let response = client.initialize().await;
    let result = StdioMcpClient::result(&response);
    assert_eq!(
        result["protocolVersion"].as_str(),
        Some(PROTOCOL_VERSION),
        "protocol version negotiation failed: {result}"
    );
    let capabilities = &result["capabilities"];
    assert!(
        capabilities.get("completions").is_none(),
        "completions must not be advertised without discoverable standard targets: {capabilities}"
    );
    assert!(
        capabilities.get("tools").is_some(),
        "tools capability must remain advertised: {capabilities}"
    );
}

#[tokio::test]
async fn standard_prompt_ref_returns_prefix_match() {
    let mut client = StdioMcpClient::spawn();
    let _init = client.initialize().await;

    let response = client
        .request(
            "completion/complete",
            json!({
                "ref": {"type": "ref/prompt", "name": "query_memory"},
                "argument": {"name": "domain", "value": "web"}
            }),
        )
        .await;
    let completion = &StdioMcpClient::result(&response)["completion"];
    assert_completion_schema_shape(completion);
    assert_eq!(completion["values"], json!(["web-api"]));
    assert_eq!(completion["total"], json!(1));
    assert_eq!(completion["hasMore"], json!(false));
}

#[tokio::test]
async fn no_match_success_includes_empty_values_array() {
    let mut client = StdioMcpClient::spawn();
    let _init = client.initialize().await;

    let response = client
        .request(
            "completion/complete",
            json!({
                "ref": {"type": "ref/prompt", "name": "query_memory"},
                "argument": {"name": "domain", "value": "zzz"}
            }),
        )
        .await;
    let completion = &StdioMcpClient::result(&response)["completion"];
    assert_completion_schema_shape(completion);
    assert_eq!(completion["values"], json!([]));
    assert_eq!(completion["total"], json!(0));
    assert_eq!(completion["hasMore"], json!(false));
}

#[tokio::test]
async fn private_ref_shape_still_works() {
    let mut client = StdioMcpClient::spawn();
    let _init = client.initialize().await;

    let response = client
        .request(
            "completion/complete",
            json!({
                "ref": {"ref/prompt": {"name": "query_memory"}},
                "argument": {"name": "domain", "value": "data"}
            }),
        )
        .await;
    let completion = &StdioMcpClient::result(&response)["completion"];
    assert_completion_schema_shape(completion);
    assert_eq!(completion["values"], json!(["data-processing"]));
}

#[tokio::test]
async fn invalid_and_unsupported_targets_get_protocol_error() {
    let mut client = StdioMcpClient::spawn();
    let _init = client.initialize().await;

    for (label, params) in [
        (
            "unknown prompt name",
            json!({
                "ref": {"type": "ref/prompt", "name": "no_such_prompt"},
                "argument": {"name": "domain", "value": "web"}
            }),
        ),
        (
            "resource reference",
            json!({
                "ref": {"type": "ref/resource", "uri": "memory://episodes/{id}"},
                "argument": {"name": "id", "value": "abc"}
            }),
        ),
        (
            "unsupported reference type",
            json!({
                "ref": {"type": "ref/tool", "name": "query_memory"},
                "argument": {"name": "domain", "value": "web"}
            }),
        ),
        (
            "missing prompt name",
            json!({
                "ref": {"type": "ref/prompt"},
                "argument": {"name": "domain", "value": "web"}
            }),
        ),
    ] {
        let response = client.request("completion/complete", params).await;
        assert_eq!(
            StdioMcpClient::error_code(&response),
            -32602,
            "{label} must produce Invalid params (-32602): {response}"
        );
        assert!(
            response["result"].is_null(),
            "{label} must not carry a result payload: {response}"
        );
    }
}
