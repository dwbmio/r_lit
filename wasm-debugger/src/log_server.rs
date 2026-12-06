//! Pure-Rust Tokio HTTP log collector for WeChat Mini-Game DevTools & real devices.
//!
//! Protocol-compatible with `game.js` console forwarding (default `127.0.0.1:9421`;
//! pass `--allow-lan` to bind `0.0.0.0` for same-LAN real devices).

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const RING_MAX: usize = 3000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: u64,
    pub level: String,
    pub args: Vec<Value>,
    pub ts: u64,
}

#[derive(Debug, Default)]
struct ServerState {
    log_count: u64,
    error_count: u64,
    warn_count: u64,
    done_seen: bool,
    done_reason: Option<String>,
    ring: VecDeque<LogEntry>,
    mem_snapshots: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogServerSummary {
    pub bind_addr: String,
    pub duration_secs: u64,
    pub log_count: u64,
    pub error_count: u64,
    pub warn_count: u64,
    pub done_seen: bool,
    pub done_reason: Option<String>,
    pub mem_snapshots_count: usize,
    pub output_log: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn format_args(args: &[Value]) -> String {
    args.iter()
        .map(|a| match a {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

async fn write_http(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: POST, GET, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    if !body.is_empty() {
        let _ = stream.write_all(body).await;
    }
}

async fn handle_conn(mut stream: TcpStream, state: Arc<Mutex<ServerState>>, quiet_stdout: bool) {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;

    loop {
        let n = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp)).await {
            Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
            Ok(Ok(n)) => n,
        };
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none()
            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            let head_str = String::from_utf8_lossy(&buf[..pos]);
            for ln in head_str.lines() {
                if let Some((k, v)) = ln.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse::<usize>().unwrap_or(0);
                }
            }
        }
        if let Some(hend) = header_end
            && buf.len() >= hend + content_len
        {
            break;
        }
        if buf.len() > 2 * 1024 * 1024 {
            break;
        }
    }

    let Some(hend) = header_end else {
        return;
    };
    let head_str = String::from_utf8_lossy(&buf[..hend]);
    let first_line = head_str.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let body_bytes = &buf[hend..buf.len().min(hend + content_len)];

    if method == "OPTIONS" {
        write_http(&mut stream, "204 No Content", "text/plain", b"").await;
        return;
    }

    match (method, path) {
        ("GET", "/ping") => {
            write_http(&mut stream, "200 OK", "text/plain; charset=utf-8", b"pong").await;
        }
        ("POST", "/log") => {
            let parsed: Value = match serde_json::from_slice(body_bytes) {
                Ok(v) => v,
                Err(_) => {
                    write_http(&mut stream, "400 Bad Request", "text/plain", b"bad-json").await;
                    return;
                }
            };
            let level = parsed
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("log")
                .to_ascii_lowercase();
            let args = parsed
                .get("args")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let ts = parsed.get("ts").and_then(Value::as_u64).unwrap_or_else(now_ms);
            let line_text = format_args(&args);

            {
                let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
                st.log_count += 1;
                if level == "error" {
                    st.error_count += 1;
                } else if level == "warn" {
                    st.warn_count += 1;
                }
                if line_text.contains("[memprobe]") {
                    st.mem_snapshots.push(line_text.clone());
                    if st.mem_snapshots.len() > 256 {
                        st.mem_snapshots.remove(0);
                    }
                }
                let seq = st.log_count;
                st.ring.push_back(LogEntry {
                    seq,
                    level: level.clone(),
                    args,
                    ts,
                });
                while st.ring.len() > RING_MAX {
                    st.ring.pop_front();
                }
            }

            if !quiet_stdout {
                println!("[wx {:<5}] {line_text}", level);
            }
            write_http(&mut stream, "200 OK", "text/plain", b"ok").await;
        }
        ("GET", "/recent") => {
            let mut since = 0u64;
            let mut tail = 0usize;
            for kv in query.split('&') {
                if let Some((k, v)) = kv.split_once('=') {
                    if k == "since" {
                        since = v.parse().unwrap_or(0);
                    } else if k == "tail" {
                        tail = v.parse().unwrap_or(0);
                    }
                }
            }
            let payload = {
                let st = state.lock().unwrap_or_else(|p| p.into_inner());
                let mut entries: Vec<LogEntry> = st
                    .ring
                    .iter()
                    .filter(|e| since == 0 || e.seq > since)
                    .cloned()
                    .collect();
                if tail > 0 && entries.len() > tail {
                    entries = entries.split_off(entries.len() - tail);
                }
                json!({
                    "logCount": st.log_count,
                    "errorCount": st.error_count,
                    "warnCount": st.warn_count,
                    "doneSeen": st.done_seen,
                    "doneReason": st.done_reason,
                    "memSnapshots": st.mem_snapshots,
                    "entries": entries,
                })
            };
            let bytes = serde_json::to_vec(&payload).unwrap_or_default();
            write_http(&mut stream, "200 OK", "application/json", &bytes).await;
        }
        ("POST", "/clear") => {
            {
                let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
                st.ring.clear();
                st.mem_snapshots.clear();
                st.log_count = 0;
                st.error_count = 0;
                st.warn_count = 0;
                st.done_seen = false;
                st.done_reason = None;
            }
            write_http(&mut stream, "200 OK", "text/plain", b"cleared").await;
        }
        ("POST", "/done") => {
            let reason = serde_json::from_slice::<Value>(body_bytes)
                .ok()
                .and_then(|v| {
                    v.get("reason")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                })
                .unwrap_or_else(|| "done".to_string());
            {
                let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
                st.done_seen = true;
                st.done_reason = Some(reason.clone());
            }
            if !quiet_stdout {
                println!("[wx done ] {reason}");
            }
            write_http(&mut stream, "200 OK", "text/plain", b"ok").await;
        }
        _ => {
            write_http(&mut stream, "404 Not Found", "text/plain", b"not-found").await;
        }
    }
}

pub async fn run_log_server(
    port: u16,
    allow_lan: bool,
    duration_secs: u64,
    output_log: Option<&Path>,
    json_mode: bool,
) -> Result<LogServerSummary> {
    let host = if allow_lan { "0.0.0.0" } else { "127.0.0.1" };
    let bind_addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| Error::Runtime(format!("绑定 {bind_addr} 失败: {e}")))?;

    if !json_mode {
        println!("[wasm-debugger log-server] listening on http://{bind_addr}");
    }

    let state = Arc::new(Mutex::new(ServerState::default()));
    let deadline = if duration_secs > 0 {
        Some(tokio::time::Instant::now() + Duration::from_secs(duration_secs))
    } else {
        None
    };

    loop {
        tokio::select! {
            res = listener.accept() => {
                if let Ok((stream, _)) = res {
                    let st = Arc::clone(&state);
                    tokio::spawn(handle_conn(stream, st, json_mode));
                }
            }
            _ = async {
                if let Some(d) = deadline {
                    tokio::time::sleep_until(d).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                break;
            }
            _ = tokio::signal::ctrl_c() => {
                break;
            }
        }
    }

    let summary = {
        let st = state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(out_path) = output_log {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let mut lines = String::new();
            for e in &st.ring {
                if let Ok(s) = serde_json::to_string(e) {
                    lines.push_str(&s);
                    lines.push('\n');
                }
            }
            fs::write(out_path, lines).map_err(|e| {
                Error::Runtime(format!("写入日志落盘文件失败 {}: {e}", out_path.display()))
            })?;
        }
        LogServerSummary {
            bind_addr,
            duration_secs,
            log_count: st.log_count,
            error_count: st.error_count,
            warn_count: st.warn_count,
            done_seen: st.done_seen,
            done_reason: st.done_reason.clone(),
            mem_snapshots_count: st.mem_snapshots.len(),
            output_log: output_log.map(|p| p.display().to_string()),
        }
    };

    Ok(summary)
}
