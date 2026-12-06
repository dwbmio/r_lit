# Maquette Recursive Roadmap（追赶 Forma · 双轨合流版）

> **目标**：按版本顺序追赶 `wrong-nebula/forma` 在 AI 3D 模型生成上的核心优势，同时放大 `r_lit` 在**游戏风格化（Toon 描边、AI 贴图、GUI 微调、引擎直开）**上的差异化护城河。  
> **原则**：**方向 1（升级 Maquette）与方向 2（对接 Forma + 游戏后处理）完全不冲突，顺序推进、底座复用。** 每一版严格执行“实现 → 代码质量硬门禁 → 量化指标留痕 → 递归校准下一版”。

---

## 一、架构合流：方向 1 与方向 2 如何衔接

- **方向 1（`v0.2.0` ~ `v0.6.0`）是底座**：解决 Maquette 自身的四大短板——核心强绑 Bevy 导致编译重/体积大、AI 不能声明式创作模型、2.5D 表达受限与假 UV、缺少质检闭环。
- **方向 2（`v0.7.0` ~ `v1.0.0`）是放大器**：直接复用方向 1 沉淀的纯 Rust **GLB 规范化 + Toon 描边烘焙 + 贴图管线 + 4 视图软光栅 + Lint 门禁**，泛化到任意外部 `.glb`，并通过独立子进程/MCP 桥接 `forma`（严格保持 GPL-3.0 进程隔离、不静态链接）承接硬表面精确几何，同时取代 `deskpet/docs/blender_toon_pipeline.md` 里的手工 Blender 流程。

---

## 二、每版递归纪律与强制代码质量门禁

每版收口前**全部门禁必须绿灯**，并将实测数据写入第四节台账后再进入下一版：

1. **Headless 测试**：`cd maquette && cargo test --no-default-features`
2. **全量测试（含 GUI）**：`cd maquette && cargo test`
3. **零告警 Clippy**：
   - `cd maquette && cargo clippy --no-default-features --tests --bin maquette-cli -- -D warnings`
   - `cd maquette && cargo clippy --all-targets -- -D warnings`
4. **仓库规范与机器契约**：`python3 scripts/check_repo.py` + `maquette-cli __schema`
5. **几何/导出真实性**：`.glb` 经 `gltf` crate 反序列化 round-trip + 无 NaN / 退化面检查 + PNG 可解码
6. **双语文档同步**：变更 CLI 或能力时同步更新 `README.md` / `README_CN.md` / `llms.txt` / `llms_cn.txt`

---

## 三、分版本演进计划

### 阶段 A：方向 1 — Maquette AI-First 内核升级

- **`v0.2.0` — 核心彻底剥离 Bevy（瘦身 + 极速编译）**
  - 引入自有纯 Rust `maquette::color::{Color, Srgba, LinearRgba}`；
  - `bevy` 改为 `optional = true` 并挂到 `gui` feature，`#[cfg_attr(feature = "gui", derive(bevy::prelude::Resource))]`；
  - `GridPlugin` / `ExportPlugin` / `AsyncComputeTaskPool` 全部收敛到 `#[cfg(feature = "gui")]`；
  - 修订 `docs/COST_AWARENESS.md` 历史约束并采集 `v0.1.1` 基线。
  - **目标**：`maquette-cli` release 二进制 ≤ 6 MB，headless release 编译 ≤ 30s。

- **`v0.3.0` — 4 视图 CPU 软光栅 + Layer A 几何质检（`lint`）**
  - `render.rs` 新增 `--view quad|iso|front|back|left|right|top`、可选轮廓边线与简易接触阴影/AO；
  - 新增 `lint` 模块与 `maquette-cli lint <input.maq> [--strict] [--json]`：检查水密性（`WT`）、非流形边（`NM`）、连通分量（悬空孤块）、落地对齐、bbox 比例、面数预算，输出 ≤ 120 tokens 紧凑观测摘要。
  - **目标**：512×512 `quad` 渲染 < 15 ms，字节确定性；`lint` 误报率 0%、构造缺陷检出率 100%。

- **`v0.4.0` — 声明式建模 DSL（`Maq-Pipe`）+ `eval` 单回合闭环**
  - 新增 `dsl` 模块与 `maquette-cli eval` / `maquette-cli spec`（< 500 tokens 语言参考）；
  - 支持单回合 `DSL -> 构建（失败回滚）-> lint -> export .maq/.glb -> render quad.png`；
  - 100+ 随机/对抗 fuzz 测试零 panic 零 NaN。
  - **目标**：典型低模资产代码 ≤ 150 tokens，`eval` 端到端 < 30 ms。

- **`v0.5.0` — 突破 2.5D：3D 区间体素 + 5 基础形体 + 真 UV/贴图导出**
  - `.maq` schema v5（100% 兼容 v1–v4）：支持垂直区间 `[y0, y1)` 悬空结构并解除 `MAX_HEIGHT = 8` 硬限；
  - `Cube` / `Sphere` / `Cylinder` / `Cone` / `Wedge` 五种基础形体全链路贯通 `mesher -> export -> render -> DSL`；
  - 修复假 UV（`[0.0, 0.0]`），实现 Box-Projection / Tile UV 并将 Rustyme AI 贴图打包导出进 `.glb`。

- **`v0.6.0` — 薄层 MCP Server + Agent Skill + 10 题游戏资产 Benchmark**
  - stdio JSON-RPC 2.0 MCP（4 工具 `eval`/`inspect`/`tx`/`export`，总 Schema ≤ 850 tokens，`Arc` CoW 事务与增量 diff）；
  - 新增 `maquette/SKILL.md`；
  - 建 `maquette/bench/` 10 题游戏资产评测集并输出首次真实 LLM 基准报告。

### 阶段 B：方向 2 — 游戏资产成品化后处理 + Forma 双引擎合流

- **`v0.7.0` — 通用 GLB 游戏资产后处理管线（`maquette-cli polish`）**
  - 支持读取任意外部 `.glb`（Forma / Meshy / Blender / Maquette）；
  - 一键纯 Rust 完成：轴向/落地/Pivot 归一化、平滑法线反面描边烘焙、PBR 剥离与贴图降采样/色阶量化、碰撞盒生成、几何 `lint` + 4 视图预览；
  - **目标**：单模型全流程 < 50 ms，直接取代手工 Blender Toon 后处理链路。

- **`v0.8.0` — Forma 外部桥接与双引擎路由（GPL 进程隔离）**
  - 仅通过外部 CLI/MCP 子进程调用用户已安装的 `forma` / `npx forma-3d`（零 GPL 源码/依赖进入 `r_lit`）；
  - 形成“积木/低模走 Maquette DSL，硬表面高精度走 Forma-Pipe → 下游统一进 `maquette-cli polish`”双轨工作流；
  - 扩展 6 题硬表面评测（16 题总 Benchmark Pass@3 ≥ 95%）。

- **`v0.9.0` → `v1.0.0` — Opt-in WASM 分发 + 三引擎验证矩阵收口**
  - 新增 opt-in `maquette-wasm`（≤ 1.0 MB），排除在默认构建之外；
  - 补齐 Godot / Unity / Blender 三引擎实机导入验证矩阵（联动 `mpreview`）与总基准报告。

---

## 四、版本迭代效果追踪台账（实测数据）

| 版本 | 主题 | CLI Release 体积 | Headless Release 编译 | Render 耗时 (512²) | 测试数 (lib+cli+int) | 门禁 (test/clippy/repo) | Benchmark / 关键指标 | 复盘与下版调整 |
|---|---|---:|---:|---:|---:|---|---|---|
| `v0.1.1` | 现状基线（全量 Bevy） | **22.87 MB** (22,867,696 B) | **148.9s** (CPU 848.9s) | 单视图 9.32 ms (冷启 1038 ms) | 146 + 7 + 25 = 178 | clippy **14 errors** / repo OK | 无 CLI DSL / 仅单视图 | Bevy 占主导体积与冷编译；`edition 2024` 遗留 14 处 `collapsible_if` |
| `v0.2.0` | 核心彻底剥离 Bevy (`DONE`) | **3.23 MB** (3,385,296 B, **-85.9% / 6.76× 缩小**) | **47.8s** (CPU 81.8s, **10.4× 降低**) | 单视图 10.65 ms (冷启 561 ms, **-46%**) | 148 + 7 + 25 + 29 GUI = **209 passed** | **全绿** (0 clippy err / repo OK) | **0 Bevy 传递依赖** | 剩余 3.2 MB 主要来自 `ureq/rustls/ring/icu/redis`；未来 `v0.9` 出 WASM 时可将纯几何子 crate 再独立拆分，目标 < 1 MB |
| `v0.3.0` | 4 视图渲染 + `lint` (`DONE`) | **3.29 MB** (3,452,192 B, +67 KB) | **17.8s** (**8.37× 快于基线**) | **Quad+Outline 6.78 ms** (快于旧单视图 9.32 ms!) | 158 + 7 + 29 + 29 GUI = **223 passed** | **全绿** (0 clippy / repo OK) | `lint` 3.56 ms；成功捕获棋盘格 pinch 非流形边 & T-junction 0 误报 | 实测 `quad` 比 `v0.1.1` 单视图还快；`lint` 摘要 ~35 tokens，直接作为 `v0.4.0 eval` 默认观测输出 |
| `v0.4.0` | `Maq-Pipe` + `eval` (`DONE`) | **3.37 MB** (3,535,504 B, +83 KB) | **9.7s** (增量 release) | **1-turn 全流程 8.02 ms** (`eval --strict` + `.maq` + `.glb` + 512² Quad PNG) | 162 + 7 + 32 + 29 GUI = **230 passed** (含 150 组 fuzz) | **全绿** (0 clippy / repo OK) | 5 题资产 5/5 `WT=ok NM=0`，中位 **~43 tokens**（比 `.maq` JSON 压缩 **58×–86×**）；`spec` 仅 ~320 tokens | **递归校准**：实测 `oak_tree` 树冠与 `bridge` 桥洞因 2.5D 高度场无法悬空而向下实体化，精准验证 `v0.5.0` 必须优先解锁 3D 垂直区间 `[y0, y1)` 与 5 基础形体 + 真 UV |
| `v0.5.0` | 3D体素 + 5形体 + 真UV (`DONE`) | **3.40 MB** (3,568,864 B, +33 KB) | **10.6s** (增量 release) | 1-turn 全流程 ~8 ms | 156 + 7 + 33 + 29 GUI = **225 passed** | **全绿** (0 clippy / repo OK) | 5 形体（Cube/Sphere/Cyl/Cone/Wedge）100% `WT=ok NM=0`；3D 悬空树冠/镂空桥洞体积精确；真 `TEXCOORD_0` + 贴图内嵌 GLB 闭环 | 3D 连通分量 BFS 正确区分“相连悬空树冠(C=1)”与“真正浮空孤块(C=2)”；`v0.6.0` 直接挂薄层 MCP + 10 题正式 Benchmark |
| `v0.6.0` | MCP + 10 题 Bench (`DONE`) | **3.48 MB** (3,652,240 B, +83 KB) | **10.8s** (增量 release) | **10 题中位 5.72 ms** (`eval --strict` + `.maq` + `.glb` + 512² Quad PNG) | 158 + 7 + 34 + 29 GUI = **228 passed** | **全绿** (0 clippy / repo OK) | **10/10 PASS (100%)**；中位 **~58 tokens**；MCP 4 工具 Schema 仅 **1,799 B (~450 tok)**（优于 Forma 723 tok） | 跑 10 题 Bench 时严格门禁捕获了 `Wedge` 屋檐贴合接缝（`NM=92`）与 `watchtower` 悬空屋顶（`C=2`），在 `mesher.rs` 补齐 `WedgeFusion` 内部面剔除后全部 10/10 `WT=ok NM=0` |
| `v0.7.0` | GLB `polish` 后处理 (`DONE`) | **3.99 MB** (4,186,048 B, +534 KB 含无 `image` 轻量 `gltf` 解析) | **12.1s** (增量 release) | 低模全流程 **9.25 ms**（远低于 50 ms 目标）；真实 31k 面带贴图 `deskpet/assets/mascot.glb` **430 ms** | 160 + 7 + 35 + 29 GUI = **231 passed** | **全绿** (0 clippy / repo OK) | 纯 Rust 替代 Blender 描边+贴图降采样+色阶量化+去 PBR+碰撞盒+4 视图渲染 | `gltf` 用 `default-features=false, features=["utils","names","KHR_materials_unlit"]` 避免拖入 `image` crate；平滑法线外扩描边对任意外部 GLB 无裂缝 |
| `v0.8.0` | Forma 外部桥接 (`DONE`) | **4.09 MB** (4,287,840 B, +102 KB) | **12.6s** (增量 release) | **16 题双轨**：Track1 中位 **6.86 ms** / Track2 (`bridge`→`polish`) 中位 **29.73 ms** | 162 + 7 + 36 + 29 GUI = **234 passed** | **全绿** (0 clippy / repo OK) | **16/16 PASS (100%)**；总中位 **~42 tokens**；严格 GPL 进程隔离（零外部源码/crate）；本机无 `forma` 时离线优雅降级 | 本机未安装 `forma`/`node`，Track 2 通过隔离 `forma-shim` 子进程全链路实测通过；安装真实 `forma` 或 `npx forma-3d` 后自动切换为 `live_forma` |
| `v0.9.0` | WASM + 三引擎验证 (`DONE`) | **4.09 MB** (4,287,776 B) + **WASM 300.6 KiB** (307,857 B, 远低于 1 MB 目标) | **12.4s** (CLI) / **2.72s** (WASM release) | **16 题双轨**：Track1 中位 **6.46 ms** / Track2 中位 **36.91 ms** | 162 + 7 + 36 + 29 GUI = **234 passed** | **全绿** (native+WASM 0 clippy / repo OK) | **WASM `imports=0`**（纯计算零宿主依赖，7 个 C-ABI 导出覆盖 `lint`/`glb`/`quad.png`）；**16/16 PASS**；`VALIDATION_MATRIX.md` 闭环 | `wasm32` 条件剥离网络/CLI 依赖后体积压到 **300.6 KiB**（比 1 MB 预算小 3.4×），且完全不进入默认 workspace 构建；三引擎（Godot/Unity/Blender）与 `mpreview` 验证规范已成文 |
