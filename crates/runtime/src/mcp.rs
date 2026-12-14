//! Minimal stateless Streamable HTTP endpoint. The only exposed method that
//! crosses into the upstream executable is the allow-listed recovery tool.
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::Semaphore,
    time::{Duration, timeout},
};
static ACTIVE: Semaphore = Semaphore::const_new(2);
const LIMIT: u64 = 32 * 1024 * 1024;
fn error(id: Value, code: i64, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}
async fn retrieve(arguments: &Value) -> Result<Value> {
    let mut child = Command::new("/opt/caveman/bin/caveman-mcp")
        .env_clear()
        .env("CAVEMAN_HOME", "/state/caveman")
        .env("CAVEMAN_CCR_DB", "/state/caveman/ccr.db")
        .env("CAVEMAN_TELEMETRY", "0")
        .env("CAVEMAN_OFFLINE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().context("mcp stdin")?;
    let output = child.stdout.take().context("mcp stdout")?;
    let mut reader = BufReader::new(output.take(LIMIT));
    for request in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"caveman-stack","version":"2"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"caveman_retrieve","arguments":arguments}}),
    ] {
        input.write_all(&serde_json::to_vec(&request)?).await?;
        input.write_all(b"\n").await?;
        if let Some(id) = request.get("id") {
            let mut buf = Vec::new();
            let n = reader.read_until(b'\n', &mut buf).await?;
            ensure!(n > 0 && buf.last() == Some(&b'\n'), "MCP limit exceeded");
            let mut reply: Value = serde_json::from_slice(&buf)?;
            ensure!(
                reply.get("id") == Some(id) && reply["result"].is_object(),
                "MCP failed"
            );
            if id == 2 {
                drop(input);
                let _ = child.kill().await;
                return Ok(reply["result"].take());
            }
        }
    }
    anyhow::bail!("MCP response missing")
}
fn valid(a: &Value) -> bool {
    a.as_object().is_some_and(|o| {
        o.keys()
            .all(|k| matches!(k.as_str(), "recovery_handle" | "query"))
    }) && a["recovery_handle"]
        .as_str()
        .is_some_and(|h| !h.trim().is_empty() && h.len() <= 1024)
        && a.get("query")
            .is_none_or(|q| q.as_str().is_some_and(|s| s.len() <= 32768))
}
async fn rpc(Json(req): Json<Value>) -> Response {
    let id = req["id"].clone();
    if req["jsonrpc"] != "2.0" || (!id.is_number() && !id.is_string() && !id.is_null()) {
        return error(Value::Null, -32600, "Invalid request");
    }
    let result = match req["method"].as_str().unwrap_or("") {
        "initialize" => {
            let version = req["params"]["protocolVersion"]
                .as_str()
                .filter(|v| {
                    matches!(
                        *v,
                        "2025-11-25" | "2025-06-18" | "2025-03-26" | "2024-11-05"
                    )
                })
                .unwrap_or("2025-03-26");
            json!({"protocolVersion":version,"serverInfo":{"name":"caveman","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
        }
        "notifications/initialized" | "notifications/cancelled" => {
            return StatusCode::ACCEPTED.into_response();
        }
        "ping" => json!({}),
        "tools/list" => {
            json!({"tools":[{"name":"caveman_retrieve","description":"Retrieve original compressed content using an exact recovery handle. Optional query selects records.","inputSchema":{"type":"object","properties":{"recovery_handle":{"type":"string","minLength":1,"maxLength":1024},"query":{"type":"string","maxLength":32768}},"required":["recovery_handle"],"additionalProperties":false}}]})
        }
        "tools/call" => {
            let a = &req["params"]["arguments"];
            if req["params"]["name"] != "caveman_retrieve" || !valid(a) {
                return error(id, -32602, "Expected recovery handle and optional query");
            }
            let Ok(_slot) = ACTIVE.try_acquire() else {
                return error(id, -32000, "Recovery busy");
            };
            match timeout(Duration::from_secs(30), retrieve(a)).await {
                Ok(Ok(v)) => v,
                _ => {
                    return error(
                        id,
                        -32000,
                        "Recovery unavailable or result too large; try a query",
                    );
                }
            }
        }
        _ => return error(id, -32601, "Unsupported method"),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
pub async fn serve() -> Result<()> {
    let app = Router::new()
        .route("/mcp", post(rpc))
        .layer(DefaultBodyLimit::max(65536));
    axum::serve(tokio::net::TcpListener::bind("127.0.0.1:8788").await?, app).await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allow_only_retrieval_arguments() {
        assert!(valid(&json!({"recovery_handle":"ccr_test","query":"item"})));
        assert!(!valid(&json!({"recovery_handle":"ccr_test","exec":"no"})));
        assert!(!valid(&json!({"recovery_handle":" "})));
        assert!(!valid(&json!({"recovery_handle":"foo","query":false})));
    }
}
