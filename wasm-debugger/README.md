# wasm-debugger

Pure-Rust standalone CLI consolidating WASM & WeChat Mini-Game package release gates, HTTP log collection, boot smoke checking, and real-device DevTools preview/debugging into a single `crates/rlit_cli` v1 binary.

## Commands

| Command | Effects | Purpose |
|---|---|---|
| `verify-package` | `read-only` | Full static release gate: 15 core shell files, relative `require()` resolution, `game.json` subpackages, size budgets (main ≤4 MiB, data ≤4 MiB, total ≤30 MiB, first-launch budget), placeholder audit, WASM + PCK checks, hot-update `manifest.json` CRC32/size verification |
| `verify-wasm` | `read-only` | Native Brotli decompression + game marker, `ARCRATE_OFFLINE_ONLY=1`, `ARCRATE_PROD_CLEAN=1`, dev-tools symbol prohibition, and WASM `Memory` section limits inspection |
| `verify-pck` | `read-only` | Native Brotli decompression + Godot `GDPC` format-3 header, directory offset, and zero `rust.gdextension` entry / active `project.binary` reference check |
| `log-server` | `external` | Tokio HTTP log collector (default `127.0.0.1:9421`, `--allow-lan` for same-LAN real devices), compatible with `/ping`, `/log`, `/recent`, `/clear`, `/done` and bounded `--duration-secs` capture |
| `smoke-check` | `external` | Slices logs from the latest `[game.js] boot`, asserts core boot chain + game endpoints + error budget, and analyzes `[memprobe]` snapshots |
| `device-debug` | `external` | Drives WeChat DevTools CLI (`preview`, `auto-preview`, `reload`, `open`, `auto`, `upload`) with QR artifact output and real-device `probe-mem` memory kill-line diagnostics |

## Quick Start

```bash
cd wasm-debugger && cargo build --release

# 1. Static package release gate
wasm-debugger verify-package --pkg-dir ./channels/wx-minigame-zuma --game zuma --json

# 2. Collect DevTools / real-device console logs (compatible with looplog run)
wasm-debugger log-server --port 9421 --allow-lan

# 3. Evaluate boot & game-ready smoke chain
wasm-debugger smoke-check --game zuma --port 9421 --json

# 4. Generate real-device preview QR code & analyze [memprobe]
wasm-debugger device-debug --action preview --project-dir ./channels/wx-minigame-zuma --qr-output ./qr.png --json
wasm-debugger device-debug --action probe-mem --log-port 9421 --json

# 5. Machine-call contract schema (for titan-wall auto-registration)
wasm-debugger __schema
```
