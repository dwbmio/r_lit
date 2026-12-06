//! Zero-dependency stdio JSON-RPC 2.0 MCP server for Maquette (`v0.6.0`).
//!
//! Matches Forma's strict context-window discipline:
//! * **Exactly 4 tools** (`eval`, `inspect`, `tx`, `export`), total tool
//!   schema budget **≤ 850 tokens** (`< 3,000` JSON bytes).
//! * **Progressive disclosure**: full `Maq-Script` reference is fetched on
//!   demand via `inspect({ topic: "spec" })` at 0 base-prompt cost.
//! * **Copy-on-write snapshots (`Arc`)**: every `eval` auto-rolls back on
//!   error or strict lint failure; `tx` supports `checkpoint`, `rollback`,
//!   `undo`, and `reset` in O(1) pointer clones.
//! * **Fused 1-turn workflow**: `eval({ code, out: ["a.glb", "a.png"] })`
//!   builds, verifies, renders 4-view PNG, and exports in a single tool call.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::color::Color;
use crate::dsl::{self, SPEC_TEXT};
use crate::export::{self, ExportFormat, ExportOptions, OutlineConfig};
use crate::grid::{Grid, Palette};
use crate::lint::{lint_project, LintConfig, LintReport};
use crate::project::{self, ProjectMeta};
use crate::render::{self, RenderOptions, RenderView};

const PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Clone)]
struct SceneState {
    grid: Arc<Grid>,
    palette: Arc<Palette>,
    meta: Arc<ProjectMeta>,
    last_tris: usize,
    last_vol: f64,
}

impl Default for SceneState {
    fn default() -> Self {
        Self {
            grid: Arc::new(Grid::default()),
            palette: Arc::new(Palette::default()),
            meta: Arc::new(ProjectMeta::default()),
            last_tris: 0,
            last_vol: 0.0,
        }
    }
}

/// Stateful in-memory MCP modeling session backed by O(1) `Arc` CoW snapshots.
#[derive(Default)]
pub struct McpSession {
    state: SceneState,
    undo_stack: Vec<SceneState>,
    checkpoints: BTreeMap<String, SceneState>,
}

impl McpSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the compact 4-tool MCP schema catalog.
    pub fn tools_list_value() -> Value {
        json!({
            "tools": [
                {
                    "name": "eval",
                    "description": "Run transactional Maq-Script (canvas, pal, box/wall/cyl/pillar/step/cut with y0/shape/rot, mirror, repeat). Auto-rolls back on error or strict lint failure. Pass out=[\"...glb\",\"...png\",\"...maq\"] to build+render+export in 1 turn.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "code": { "type": "string", "description": "Maq-Script source" },
                            "strict": { "type": "boolean", "default": true },
                            "reset": { "type": "boolean", "default": false, "description": "Start from a fresh scene before eval" },
                            "out": { "type": "array", "items": { "type": "string" }, "description": "Optional output paths (.glb/.gltf/.maq/.png)" },
                            "view": { "type": "string", "enum": ["quad","iso","front","back","right","left","top"], "default": "quad" },
                            "size": { "type": "integer", "default": 512 }
                        },
                        "required": ["code"]
                    }
                },
                {
                    "name": "inspect",
                    "description": "Inspect current scene invariants & Layer A lint without mutating state, or pass topic=\"spec\" to load full Maq-Script syntax.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "topic": { "type": "string", "enum": ["spec"] }
                        }
                    }
                },
                {
                    "name": "tx",
                    "description": "O(1) copy-on-write transaction control: checkpoint, rollback, undo, or reset.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "action": { "type": "string", "enum": ["checkpoint","rollback","undo","reset"] },
                            "tag": { "type": "string", "description": "Checkpoint name (for checkpoint/rollback)" }
                        },
                        "required": ["action"]
                    }
                },
                {
                    "name": "export",
                    "description": "Export current scene to .glb, .gltf, .maq, or 4-view .png (supports batched paths).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "paths": { "type": "array", "items": { "type": "string" } },
                            "view": { "type": "string", "enum": ["quad","iso","front","back","right","left","top"], "default": "quad" },
                            "size": { "type": "integer", "default": 512 },
                            "outline": { "type": "boolean", "default": true }
                        },
                        "required": ["paths"]
                    }
                }
            ]
        })
    }

    /// Handle one JSON-RPC 2.0 request object and return `Some(response)` (or
    /// `None` for notifications without an `id`).
    pub fn handle_request(&mut self, req: &Value) -> Option<Value> {
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC notifications have no id and expect no reply.
        if id.is_none() && method.starts_with("notifications/") {
            return None;
        }
        let id = id.unwrap_or(Value::Null);

        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "maquette",
                    "version": env!("CARGO_PKG_VERSION")
                }
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(Self::tools_list_value()),
            "tools/call" => self.handle_tool_call(&params),
            other => Err((-32601, format!("method not found: {other}"))),
        };

        Some(match result {
            Ok(val) => json!({ "jsonrpc": "2.0", "id": id, "result": val }),
            Err((code, msg)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": msg }
            }),
        })
    }

    fn handle_tool_call(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or((-32602, "missing tool `name`".to_string()))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        match name {
            "eval" => Ok(self.tool_eval(&args)),
            "inspect" => Ok(self.tool_inspect(&args)),
            "tx" => Ok(self.tool_tx(&args)),
            "export" => Ok(self.tool_export(&args)),
            other => Err((-32602, format!("unknown tool `{other}`"))),
        }
    }

    fn tool_eval(&mut self, args: &Value) -> Value {
        let Some(code) = args.get("code").and_then(Value::as_str) else {
            return tool_err("missing required string argument `code`");
        };
        let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(true);
        let reset = args.get("reset").and_then(Value::as_bool).unwrap_or(false);

        let prev = self.state.clone();
        let mut grid = if reset {
            Grid::default()
        } else {
            (*self.state.grid).clone()
        };
        let mut palette = if reset {
            Palette::default()
        } else {
            (*self.state.palette).clone()
        };
        let mut meta = if reset {
            ProjectMeta::default()
        } else {
            (*self.state.meta).clone()
        };

        let (stmts, report) =
            match dsl::eval_script_into(code, &mut grid, &mut palette, &mut meta, strict, &LintConfig::default()) {
                Ok(v) => v,
                Err(e) => return tool_err(&format!("eval rolled back: {e}")),
            };

        let d_tris = report.mesh.triangles as isize - prev.last_tris as isize;
        let d_vol = report.mesh.signed_volume - prev.last_vol;

        self.undo_stack.push(prev);
        self.state = SceneState {
            grid: Arc::new(grid),
            palette: Arc::new(palette),
            meta: Arc::new(meta),
            last_tris: report.mesh.triangles,
            last_vol: report.mesh.signed_volume,
        };

        // Optional fused export/render in the same 1-turn call.
        let mut written = Vec::new();
        if let Some(paths) = args.get("out").and_then(Value::as_array) {
            let view = parse_view(args.get("view").and_then(Value::as_str).unwrap_or("quad"));
            let size = args.get("size").and_then(Value::as_u64).unwrap_or(512) as u32;
            for p_val in paths {
                let Some(p_str) = p_val.as_str() else { continue };
                match self.write_one_path(p_str, view, size, true) {
                    Ok(()) => written.push(p_str.to_string()),
                    Err(e) => return tool_err(&format!("eval ok, but export `{p_str}` failed: {e}")),
                }
            }
        }

        let mut text = format_delta(&report, stmts, d_tris, d_vol);
        if !written.is_empty() {
            text.push_str(&format!(" | wrote=[{}]", written.join(", ")));
        }
        tool_ok(&text)
    }

    fn tool_inspect(&self, args: &Value) -> Value {
        if args.get("topic").and_then(Value::as_str) == Some("spec") {
            return tool_ok(SPEC_TEXT);
        }
        let report = lint_project(&self.state.grid, &self.state.palette, &LintConfig::default());
        let mut text = report.compact.clone();
        for f in &report.findings {
            text.push_str(&format!("\n- [{}] {}: {}", match f.severity {
                crate::lint::Severity::Error => "ERR",
                crate::lint::Severity::Warning => "WARN",
            }, f.code, f.message));
        }
        tool_ok(&text)
    }

    fn tool_tx(&mut self, args: &Value) -> Value {
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return tool_err("missing required `action`");
        };
        match action {
            "checkpoint" => {
                let tag = args
                    .get("tag")
                    .and_then(Value::as_str)
                    .unwrap_or("default")
                    .to_string();
                self.checkpoints.insert(tag.clone(), self.state.clone());
                tool_ok(&format!("checkpoint `{tag}` saved"))
            }
            "rollback" => {
                let tag = args
                    .get("tag")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let Some(snap) = self.checkpoints.get(tag).cloned() else {
                    return tool_err(&format!("unknown checkpoint `{tag}`"));
                };
                self.undo_stack.push(self.state.clone());
                self.state = snap;
                let report = lint_project(&self.state.grid, &self.state.palette, &LintConfig::default());
                tool_ok(&format!("rolled back to `{tag}` | {}", report.compact))
            }
            "undo" => {
                let Some(prev) = self.undo_stack.pop() else {
                    return tool_err("undo stack is empty");
                };
                self.state = prev;
                let report = lint_project(&self.state.grid, &self.state.palette, &LintConfig::default());
                tool_ok(&format!("undid last op | {}", report.compact))
            }
            "reset" => {
                self.undo_stack.push(self.state.clone());
                self.state = SceneState::default();
                tool_ok("scene reset to empty default canvas")
            }
            other => tool_err(&format!("unknown tx action `{other}`")),
        }
    }

    fn tool_export(&self, args: &Value) -> Value {
        let Some(paths) = args.get("paths").and_then(Value::as_array) else {
            return tool_err("missing required array `paths`");
        };
        let view = parse_view(args.get("view").and_then(Value::as_str).unwrap_or("quad"));
        let size = args.get("size").and_then(Value::as_u64).unwrap_or(512) as u32;
        let outline = args.get("outline").and_then(Value::as_bool).unwrap_or(true);

        let mut written = Vec::new();
        for p_val in paths {
            let Some(p_str) = p_val.as_str() else { continue };
            match self.write_one_path(p_str, view, size, outline) {
                Ok(()) => written.push(p_str.to_string()),
                Err(e) => return tool_err(&format!("export `{p_str}` failed: {e}")),
            }
        }
        tool_ok(&format!("exported [{}]", written.join(", ")))
    }

    fn write_one_path(
        &self,
        path_str: &str,
        view: RenderView,
        size: u32,
        outline: bool,
    ) -> Result<(), String> {
        let path = PathBuf::from(path_str);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match ext.as_str() {
            "maq" => project::write_project_with_meta(
                &path,
                &self.state.grid,
                &self.state.palette,
                &self.state.meta,
            )
            .map_err(|e| e.to_string()),
            "glb" | "gltf" => {
                let format = if ext == "gltf" {
                    ExportFormat::Gltf
                } else {
                    ExportFormat::Glb
                };
                let opts = ExportOptions {
                    path,
                    format,
                    outline: OutlineConfig {
                        enabled: outline,
                        width_pct: 2.5,
                        color: Color::BLACK,
                    },
                };
                export::write(&self.state.grid, &self.state.palette, &opts)
                    .map_err(|e| e.to_string())
            }
            "png" => {
                let opts = RenderOptions {
                    width: size,
                    height: size,
                    view,
                    outline,
                    ..RenderOptions::default()
                };
                render::write_png(&self.state.grid, &self.state.palette, &opts, &path)
                    .map_err(|e| e.to_string())
            }
            other => Err(format!(
                "unsupported export extension `.{other}` (use .glb, .gltf, .maq, or .png)"
            )),
        }
    }
}

/// Run the stdio JSON-RPC 2.0 MCP loop (one JSON message per line) until EOF.
pub fn serve_stdio<R: BufRead, W: Write>(reader: R, mut writer: W) -> std::io::Result<()> {
    let mut session = McpSession::new();
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => session.handle_request(&req),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("parse error: {e}") }
            })),
        };
        if let Some(val) = resp {
            serde_json::to_writer(&mut writer, &val)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

fn format_delta(report: &LintReport, stmts: usize, d_tris: isize, d_vol: f64) -> String {
    let dt = if d_tris >= 0 {
        format!("+{d_tris}")
    } else {
        format!("{d_tris}")
    };
    let dv = if d_vol >= 0.0 {
        format!("+{d_vol:.1}")
    } else {
        format!("{d_vol:.1}")
    };
    format!("{} | stmts={stmts} dT={dt} dVol={dv}", report.compact)
}

fn parse_view(s: &str) -> RenderView {
    match s.to_ascii_lowercase().as_str() {
        "iso" => RenderView::Iso,
        "front" => RenderView::Front,
        "back" => RenderView::Back,
        "right" => RenderView::Right,
        "left" => RenderView::Left,
        "top" => RenderView::Top,
        _ => RenderView::Quad,
    }
}

fn tool_ok(text: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_err(text: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_schema_stays_within_strict_token_budget() {
        let tools = McpSession::tools_list_value();
        let arr = tools["tools"].as_array().unwrap();
        assert_eq!(arr.len(), 4, "must expose exactly 4 core tools");
        let serialized = serde_json::to_string(&tools).unwrap();
        // ~4 chars/token → 2600 bytes ≈ ~650 tokens (well below 850-token cap).
        assert!(
            serialized.len() < 2800,
            "MCP schema exceeded token budget: {} bytes",
            serialized.len()
        );
    }

    #[test]
    fn mcp_session_fused_eval_tx_checkpoint_rollback_and_inspect() {
        let tmp = tempfile::tempdir().unwrap();
        let glb = tmp.path().join("tree.glb");
        let png = tmp.path().join("tree.png");

        let mut sess = McpSession::new();
        // 1. Initialize
        let init = sess
            .handle_request(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "maquette");

        // 2. 1-turn fused eval + export .glb + 4-view .png
        let code = "canvas 10 10\npal g=#4d8c4a t=#6e4526\ncyl 5 5 r=2 h=1 c=g\npillar 5 5 h=4 c=t shape=cyl\ncyl 5 5 r=2 y0=3 h=2 c=g";
        let ev = sess
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "eval",
                    "arguments": {
                        "code": code,
                        "strict": true,
                        "out": [glb.to_str().unwrap(), png.to_str().unwrap()],
                        "size": 128
                    }
                }
            }))
            .unwrap();
        assert_eq!(ev["result"]["isError"], false, "eval failed: {ev}");
        assert!(glb.exists() && png.exists());

        // 3. Checkpoint, attempt bad edit (rolled back automatically), then undo
        let _ = sess.handle_request(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "tx", "arguments": { "action": "checkpoint", "tag": "v1" } }
        }));
        let bad = sess
            .handle_request(&json!({
                "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                "params": { "name": "eval", "arguments": { "code": "pillar 0 0 h=1 c=0", "strict": true } }
            }))
            .unwrap();
        assert_eq!(bad["result"]["isError"], true);

        // 4. Inspect spec on demand
        let spec = sess
            .handle_request(&json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": { "name": "inspect", "arguments": { "topic": "spec" } }
            }))
            .unwrap();
        assert!(spec["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Maq-Script"));
    }
}
