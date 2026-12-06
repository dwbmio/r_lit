# wasm-debugger

面向 WASM 与微信小游戏渠道包的纯 Rust 单二进制统一调试与验证工具，遵循 `crates/rlit_cli` v1 机器调用契约，将原本散落的静态校验、日志收集、冒烟判定与真机预览脚本全部收敛至单一二进制。

## 子命令一览

| 子命令 | 副作用级别 | 核心能力 |
|---|---|---|
| `verify-package` | `read-only` | 全量静态出货守门：15 项核心壳文件、相对 `require()` 解析、`game.json` 分包、体积红线（主包 ≤4 MiB、data 分包 ≤4 MiB、总计 ≤30 MiB、首启预算）、占位符检查、WASM/PCK 校验与热更 `manifest.json` 原生 CRC32 核验 |
| `verify-wasm` | `read-only` | 原生 Brotli 解压 `.wasm.br`，校验目标游戏 marker、`ARCRATE_OFFLINE_ONLY=1`、`ARCRATE_PROD_CLEAN=1`、排查 `MJDebugHud`/`dev-tools` 符号，并解析 WASM `Memory` 段上下限与真机 kill 线预警 |
| `verify-pck` | `read-only` | 原生 Brotli 解压 `index.bin.br`，校验 `GDPC` format-3、`dirOff > 0`、零 `rust.gdextension` 目录项与零 `project.binary` 活性引用 |
| `log-server` | `external` | 异步 HTTP 日志收集器（默认 `127.0.0.1:9421`，`--allow-lan` 支持局域网微信真机直推），兼容 `/ping`、`/log`、`/recent`、`/clear`、`/done` 与 `--duration-secs` 有界采集落盘 |
| `smoke-check` | `external` | 拉取 `log-server /recent` 或离线日志文件，按最后一轮 `[game.js] boot` 切片断言核心启动链、游戏终点、错误数上限及 `[memprobe]` 指标 |
| `device-debug` | `external` | 封装微信开发者工具 CLI（`preview` 输出真机体验二维码 `Artifact` / `auto-preview` / `reload` / `open` / `auto` / `upload`）及 `probe-mem` 真机内存红线诊断 |

## 快速开始

```bash
cd wasm-debugger && cargo build --release

# 1. 微信渠道包全量静态守门
wasm-debugger verify-package --pkg-dir ./channels/wx-minigame-zuma --game zuma --json

# 2. 启动模拟器 / 真机日志收集器（可直接接入 looplog run）
wasm-debugger log-server --port 9421 --allow-lan

# 3. 跑通启动与玩法终点冒烟判定
wasm-debugger smoke-check --game zuma --port 9421 --json

# 4. 生成真机体验二维码 & 诊断真机 WASM 内存峰值
wasm-debugger device-debug --action preview --project-dir ./channels/wx-minigame-zuma --qr-output ./qr.png --json
wasm-debugger device-debug --action probe-mem --log-port 9421 --json

# 5. 导出 __schema 供 titan-wall 自动注册发现
wasm-debugger __schema
```
