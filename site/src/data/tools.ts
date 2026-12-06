import type { LocalizedText } from './i18n';

export type PipelineCategory = '2d' | '3d' | 'av' | 'debug' | 'ops';
export type InstallKind = 'r2' | 'source' | 'godot';

export interface ToolCommand {
  label: LocalizedText;
  cmd: string;
}

export interface GameTool {
  slug: string;
  dir: string;
  name: string;
  binary: string;
  version: string;
  category: PipelineCategory;
  accent: 'cyan' | 'magenta' | 'gold' | 'emerald';
  featured?: boolean;
  installKind: InstallKind;
  installCmd: string;
  buildCmd: string;
  contractV1: boolean;
  platforms: string[];
  engines: string[];
  metric: LocalizedText;
  tagline: LocalizedText;
  summary: LocalizedText;
  highlights: LocalizedText[];
  commands: ToolCommand[];
  techStack: string[];
  outputs: string[];
}

export const REPO_URL = 'https://github.com/dwbmio/r_lit';
export const R2_BASE = 'https://r2.gamesci-lite.com/r_lit';
export const HFROG_BASE = 'https://hfrog.gamesci-lite.com/api/release/softwares';

export const CATEGORY_META: Record<
  PipelineCategory,
  { id: PipelineCategory; label: LocalizedText; color: 'cyan' | 'magenta' | 'gold' | 'emerald' }
> = {
  '2d': {
    id: '2d',
    label: { en: '2D & UI Assets', zh: '2D 与 UI 资产' },
    color: 'cyan',
  },
  '3d': {
    id: '3d',
    label: { en: '3D & Engine', zh: '3D 与引擎' },
    color: 'magenta',
  },
  av: {
    id: 'av',
    label: { en: 'Audio & Replay', zh: '音频与回放' },
    color: 'gold',
  },
  debug: {
    id: 'debug',
    label: { en: 'Debug & AI Loop', zh: '调试与 AI 闭环' },
    color: 'emerald',
  },
  ops: {
    id: 'ops',
    label: { en: 'Ops & Utility', zh: '运维与效率' },
    color: 'gold',
  },
};

export const GAME_TOOLS: GameTool[] = [
  {
    slug: 'mj_atlas',
    dir: 'mj_atlas',
    name: 'mj_atlas',
    binary: 'mj_atlas',
    version: '0.6.1',
    category: '2d',
    accent: 'cyan',
    featured: true,
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/mj_atlas/install.sh | bash`,
    buildCmd: 'cd mj_atlas && cargo build --release --features gui',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['Godot', 'Phaser / PixiJS', 'Unity', 'Custom 2D'],
    metric: { en: 'Earcut Mesh + UV-Stable', zh: '多边形 Mesh + UV 稳定增量' },
    tagline: {
      en: 'Game-ready sprite & texture atlas packer with polygon meshes and Godot SDK.',
      zh: '游戏级精灵图集打包器，支持多边形 Mesh、UV 稳定增量构建与 Godot SDK。',
    },
    summary: {
      en: 'Packs sprite directories into tightly optimized texture atlases using crunch tree-split bin packing, earcut polygon triangulation, and Rayon parallelism. Manifests are first-class artifacts supporting inspect, diff, verify, and tagging — plus an optional egui/wgpu visual atlas browser.',
      zh: '使用 crunch 树形装箱、earcut 多边形三角剖分与 Rayon 多核并行，将游戏精灵打包为高密度图集。把 manifest 作为一等公民支持 inspect / diff / verify / tag，并提供可选的 egui + wgpu 可视化浏览器与 Godot MeshInstance2D 插件。',
    },
    highlights: [
      {
        en: 'UV-stable incremental builds keep unchanged sprite coordinates locked across iterations',
        zh: 'UV 稳定增量构建，迭代新增素材时不破坏已有精灵 UV 坐标',
      },
      {
        en: 'Earcut polygon mesh triangulation cuts transparent overdraw on mobile & web GPUs',
        zh: 'earcut 多边形三角剖分，显著降低移动端与小游戏 GPU 透明像素过绘',
      },
      {
        en: 'Exports JSON, JSON-Array, Godot .tpsheet / .tres, with bundled GDScript MeshInstance2D SDK',
        zh: '原生导出 JSON、JSON-Array、Godot .tpsheet / .tres，内置 GDScript MeshInstance2D 加载插件',
      },
      {
        en: 'Dual-mode binary: headless CI CLI (--json / __schema) + interactive egui/wgpu GUI inspector',
        zh: 'CLI 与 GUI 双模一体：CI 无头流水线（--json / __schema）与桌面图集检视器无缝切换',
      },
    ],
    commands: [
      {
        label: { en: 'Pack sprites into Godot atlas with JSON receipt', zh: '打包精灵为 Godot 图集并输出 JSON 回执' },
        cmd: 'mj_atlas pack ./sprites -o ./dist/ui_atlas --format godot-tpsheet --polygon --json',
      },
      {
        label: { en: 'Diff two atlas manifests in CI', zh: '在 CI 中比对两版图集 manifest 变更' },
        cmd: 'mj_atlas diff ./v1/atlas.json ./v2/atlas.json --json',
      },
      {
        label: { en: 'Verify atlas integrity & checksums', zh: '校验图集完整性与哈希一致性' },
        cmd: 'mj_atlas verify ./dist/ui_atlas.json --json',
      },
    ],
    techStack: ['Rust 2024', 'crunch', 'earcut', 'rayon', 'egui + wgpu'],
    outputs: ['PNG Atlas', 'JSON / JSON-Array', 'Godot .tpsheet / .tres', 'Sidecar .log'],
  },
  {
    slug: 'ui-trim',
    dir: 'ui-trim',
    name: 'ui-trim',
    binary: 'ui-trim',
    version: '0.2.0',
    category: '2d',
    accent: 'cyan',
    featured: true,
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/ui-trim/install.sh | bash`,
    buildCmd: 'cd ui-trim && cargo build --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['Any 2D Engine', 'Godot', 'Unity', 'Cocos', 'Phaser'],
    metric: { en: 'Pure Rust u8 Kernel · 0 OpenCV', zh: '纯 Rust u8 掩码核 · 零 OpenCV' },
    tagline: {
      en: 'Clean AI-generated game UI PNGs into tight transparent sprites.',
      zh: '一键清理 AI 生成的游戏 UI 素材，输出干净紧致的透明 PNG。',
    },
    summary: {
      en: 'Purpose-built for AI art workflows: samples edge matte color clusters, flood-fills only edge-connected pseudo-transparent checkerboards and red crop guide lines, applies 1px morphology cleanup + optional alpha feathering, and outputs a tightly padded RGBA PNG with throughput & timing metrics.',
      zh: '专为 AI 美术工作流打造：自动采样边缘背景色簇，仅对边缘连通的伪透明背景、棋盘格与红色裁切线做泛洪清除，辅以 1px 形态学去噪与边缘羽化，最终裁切为带可配 padding 的紧致 RGBA PNG。',
    },
    highlights: [
      {
        en: 'Removes fake checkerboards, matte halos, and edge-connected red crop guides without harming interior pixels',
        zh: '精准剔除伪透明棋盘格、杂色底边与边缘连通红线，不误伤图标内部颜色',
      },
      {
        en: 'Configurable padding (4-6px icons, 8-16px glow) and 0-3px alpha feathering',
        zh: '可精细调节留白（按钮/图标 4–6px，发光件 8–16px）与 0–3px 边缘羽化',
      },
      {
        en: 'Zero OpenCV bloat — single static pure-Rust CPU binary with specialized u8 mask kernel',
        zh: '无 OpenCV 重依赖，纯 Rust 单二进制专用 u8 掩码核，冷启动即跑',
      },
      {
        en: 'JSON quality telemetry reports alpha_ratio, trim_bbox, removed_pixels, and MP/s throughput',
        zh: 'JSON 回执自带 alpha_ratio、trim_bbox、吞吐率与阶段耗时，便于 Agent 自动质检',
      },
    ],
    commands: [
      {
        label: { en: 'Clean AI-generated UI icon with red guide removal', zh: '清洗 AI 生成 UI 图标并移除红色裁切线' },
        cmd: 'ui-trim --input raw_icon.png --output clean_icon.png --padding 6 --feather 2 --remove-red-guides --json',
      },
      {
        label: { en: 'Preserve wider padding for glowing VFX badges', zh: '为发光特效徽章保留更宽呼吸留白' },
        cmd: 'ui-trim --input glow_badge.png --output badge.png --padding 12 --alpha-threshold 4 --json',
      },
    ],
    techStack: ['Rust', 'image (PNG RGBA8)', 'u8 Mask Morphology', 'rlit_cli'],
    outputs: ['Tight RGBA8 PNG', 'JSON Telemetry Envelope', 'Sidecar .log'],
  },
  {
    slug: 'textexture',
    dir: 'textexture',
    name: 'textexture',
    binary: 'textexture',
    version: '0.2.0',
    category: '2d',
    accent: 'cyan',
    featured: true,
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/textexture/install.sh | bash`,
    buildCmd: 'cd textexture && cargo build --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['Godot', 'Cocos', 'Phaser', 'Unity'],
    metric: { en: 'tiny-skia + BMFont Atlas', zh: '矢量光栅化 + BMFont 字图' },
    tagline: {
      en: 'Stylized game art-text & BMFont atlas generator from one CLI command.',
      zh: '一行命令渲染商用级游戏艺术字贴图与 BMFont 位图字体图集。',
    },
    summary: {
      en: 'Renders crisp game titles, damage numbers, HUD banners, and bitmap font atlases using tiny-skia vector rasterization and cosmic-text shaping. Stack repeatable shadow, stroke, gradient, glow, and neon effects with auto-fit width scaling up to 1920x1920px.',
      zh: '基于 tiny-skia 矢量光栅化与 cosmic-text 排版引擎，快速生成游戏标题、伤害数字、HUD 横幅与 BMFont 位图字集。支持自由叠加阴影、描边、多段渐变、发光与霓虹特效，并支持宽度自适应缩放。',
    },
    highlights: [
      {
        en: 'Composable effect pipeline: shadow, stroke/outline, gradient, glow, and neon via repeatable -e flags',
        zh: '可组合特效管线：通过多组 -e 参数自由叠加阴影、描边、渐变、发光与霓虹',
      },
      {
        en: 'Built-in bmfont subcommand outputs ready-to-import .fnt + PNG glyph atlases for game engines',
        zh: '内置 bmfont 子命令，直接产出游戏引擎即用的 .fnt 描述文件与 PNG 字图',
      },
      {
        en: 'Full Unicode & CJK text shaping via cosmic-text with local .ttf/.otf font discovery',
        zh: '依托 cosmic-text 完整支持中英文混排与系统/本地 .ttf/.otf 字体检索',
      },
      {
        en: 'Transparent PNG output or multi-stop angled gradients & image backdrops',
        zh: '支持纯透明底 PNG、自定义角度多色渐变或底图合成',
      },
    ],
    commands: [
      {
        label: { en: 'Render neon arcade game title on transparent PNG', zh: '渲染透明底街机霓虹游戏标题' },
        cmd: 'textexture --json render "LEVEL UP!" -s 96 --transparent -e stroke:width=6,color=#101628 -e neon:color=#00e5ff -o level_up.png',
      },
      {
        label: { en: 'Generate BMFont damage number atlas', zh: '生成游戏伤害数字 BMFont 图集' },
        cmd: 'textexture --json bmfont "0123456789+-!CRIT" -s 64 -e stroke:width=4,color=#000000 -o dmg_font',
      },
    ],
    techStack: ['Rust', 'tiny-skia', 'cosmic-text', 'BMFont', 'rlit_cli'],
    outputs: ['RGBA PNG', 'BMFont .fnt + Atlas', 'JSON Envelope'],
  },
  {
    slug: 'img_resize',
    dir: 'img_resize',
    name: 'img_resize',
    binary: 'img_resize',
    version: '0.4.0',
    category: '2d',
    accent: 'cyan',
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/img_resize/install.sh | bash`,
    buildCmd: 'cd img_resize && cargo build --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['Godot', 'WeChat Mini-Game', 'Cocos', 'Web / H5'],
    metric: { en: '$engine_$channel.yml Presets', zh: '引擎×渠道 YAML 预设优化' },
    tagline: {
      en: 'Offline multi-threaded game texture resizer and channel budget optimizer.',
      zh: '本地离线多线程游戏贴图缩放与渠道包体预算优化器。',
    },
    summary: {
      en: 'Audits, resizes, and compresses game textures (PNG/JPG/WebP/BMP/GIF/TIFF) in parallel using declarative $engine_$channel.yml profiles (such as godot_wx-minip.yml). Built for strict mini-game and mobile bundle size budgets with dry-run reporting.',
      zh: '面向小游戏与移动端严苛包体限制，基于声明式 $engine_$channel.yml 规则（如 godot_wx-minip.yml）并行批量审校、缩放并压缩贴图，完全离线运行并支持 dry-run 报告输出。',
    },
    highlights: [
      {
        en: 'Declarative $engine_$channel.yml presets infer engine & target platform budgets automatically',
        zh: '按 $engine_$channel.yml 自动推断引擎与渠道规范（如微信小游戏首包限制）',
      },
      {
        en: 'Multi-threaded offline processing across PNG, JPEG, WebP, BMP, GIF, and TIFF',
        zh: '全本地离线多线程并发处理 PNG / JPEG / WebP / BMP / GIF / TIFF',
      },
      {
        en: 'Dry-run mode & JSON audit reports prevent accidental destructive overwrites in CI',
        zh: '内置 --dry-run 演练与 JSON 审计报告，适配自动化资产闸门',
      },
    ],
    commands: [
      {
        label: { en: 'Initialize an engine/channel optimization profile', zh: '初始化引擎×渠道贴图优化配置' },
        cmd: 'img_resize profile init godot_wx-minip -o godot_wx-minip.yml --json',
      },
      {
        label: { en: 'Batch optimize game assets directory', zh: '按规则批量优化游戏贴图目录' },
        cmd: 'img_resize optimize godot_wx-minip.yml ./assets/textures -o ./dist/textures --json',
      },
    ],
    techStack: ['Rust', 'rayon', 'YAML Profiles', 'WebP / PNG / JPEG'],
    outputs: ['Optimized PNG/JPG/WebP', 'Audit Report', 'JSON Envelope'],
  },
  {
    slug: 'maquette',
    dir: 'maquette',
    name: 'maquette',
    binary: 'maquette / maquette-cli',
    version: '0.1.1',
    category: '3d',
    accent: 'magenta',
    featured: true,
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/maquette/install.sh | bash`,
    buildCmd: 'cd maquette && cargo build --no-default-features --bin maquette-cli --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64'],
    engines: ['Bevy 0.18', 'Godot', 'Unity', 'Three.js / WebGPU'],
    metric: { en: 'Bevy GUI + Headless CLI', zh: 'Bevy 建模器 + 无头 CLI' },
    tagline: {
      en: 'Kit-based low-poly 3D asset forge exporting glTF/GLB, outlines, and 2D sprites.',
      zh: 'Kit 模块化 Low-Poly 3D 资产锻造工具，导出 glTF/GLB、描边模型与 2D 精灵。',
    },
    summary: {
      en: 'Dual-frontend low-poly 3D modeling suite built on Bevy 0.18 and a window-free core crate. Stack modular kits interactively in the GUI or run headless maquette-cli in CI to validate .maq scenes, swap color palettes, bake outlines, render 2D sprites, and export glTF/GLB.',
      zh: '基于 Bevy 0.18 与无窗口核心库构建的双端 Low-Poly 建模套件：既可在 GUI 中像搭积木一样快速堆叠模型，也可在 CI 中用无头 maquette-cli 校验 .maq 场景、批量换色板、生成描边、渲染 2D 精灵与导出 GLB。',
    },
    highlights: [
      {
        en: 'Window-free core library powers both interactive Bevy GUI and zero-GPU-context headless CLI',
        zh: '无窗口核心架构同时驱动 Bevy 交互式建模器与纯无头 CI 命令行',
      },
      {
        en: 'One-step export to glTF/GLB with configurable inverted-hull toon outline width & color',
        zh: '一键导出 glTF/GLB，支持内置可调宽度与颜色的卡通外轮廓描边',
      },
      {
        en: 'Palette export/import enables instant biome & skin recoloring across asset families',
        zh: '支持调色板导入/导出，快速生成同系列不同皮肤与主题配色资产',
      },
      {
        en: 'Headless software render produces consistent 2D sprite/icon thumbnails straight from .maq files',
        zh: '无头渲染子命令直接将 .maq 3D 模型输出为统一视角的 2D PNG 图标或精灵',
      },
    ],
    commands: [
      {
        label: { en: 'Export low-poly kit to GLB with toon outline', zh: '导出带卡通描边的 GLB 3D 模型' },
        cmd: 'maquette-cli export hero_knight.maq -o hero_knight.glb --outline-width 2.5 --outline-color #000000 --json',
      },
      {
        label: { en: 'Render 2D sprite preview from .maq headless', zh: '无头渲染 3D 模型为 512px 2D 预览图' },
        cmd: 'maquette-cli render hero_knight.maq -o hero_preview.png --width 512 --height 512 --json',
      },
      {
        label: { en: 'Batch recolor model using JSON palette', zh: '使用 JSON 调色板一键换色' },
        cmd: 'maquette-cli palette import hero_knight.maq --from dark_biome.json -o hero_dark.maq --json',
      },
    ],
    techStack: ['Rust 2024', 'Bevy 0.18', 'bevy_egui', 'glTF 2.0 / GLB', 'rlit_cli'],
    outputs: ['.glb / .gltf', '2D PNG Renders', 'Palette JSON', '.maq Scene'],
  },
  {
    slug: 'audiogen',
    dir: 'audiogen',
    name: 'audiogen',
    binary: 'audiogen',
    version: '0.1.0',
    category: 'av',
    accent: 'gold',
    featured: true,
    installKind: 'source',
    installCmd: 'cd audiogen && cargo build --release',
    buildCmd: 'cd audiogen && cargo build --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['Godot', 'Unity', 'Bevy', 'Phaser / WebAudio'],
    metric: { en: 'Procedural SFX + Pure-Rust Codecs', zh: '程序化 SFX + 纯 Rust 编解码' },
    tagline: {
      en: 'Pure-Rust game audio pipeline: offline procedural SFX, MP3/WAV/FLAC encoding, and async AI music jobs.',
      zh: '纯 Rust 游戏音频管线：离线程序化 SFX 合成、MP3/WAV/FLAC 编码与异步 AI 音乐任务。',
    },
    summary: {
      en: 'Drives your entire game audio manifest from a single JSON spec. Synthesize retro and modern procedural SFX completely offline, encode directly to MP3 (shine-rs), WAV, or FLAC (flacenc) with zero FFmpeg dependency, and optionally dispatch async MiniMax music/voice jobs over pure-Rust SSH.',
      zh: '通过一份 JSON 任务清单统一驱动游戏全量音频资产：离线合成程序化游戏音效，无需 FFmpeg 即可纯 Rust 编码输出 MP3/WAV/FLAC，并支持经纯 Rust SSH 异步提交和回收 AI 音乐/配音任务。',
    },
    highlights: [
      {
        en: 'Offline procedural SFX synthesis directly from declarative JSON game audio manifests',
        zh: '基于声明式 JSON 音频清单离线合成程序化游戏 SFX，可重复复现',
      },
      {
        en: 'Pure-Rust encoding & decoding (shine-rs MP3, flacenc FLAC, symphonia, native WAV)',
        zh: '纯 Rust 音频编解码栈（MP3 / WAV / FLAC / OGG / AAC），零外部命令行依赖',
      },
      {
        en: 'Async submit / collect / install workflow with .pending.json resumable job tracking',
        zh: '支持 submit / collect / install 断点续传式异步任务流，一键安装到游戏资源目录',
      },
      {
        en: 'Built-in pure-Rust SSH transport (russh) — no system ssh binary required',
        zh: '内置 russh 纯 Rust SSH 传输，跨平台无需依赖宿主机 ssh 命令',
      },
    ],
    commands: [
      {
        label: { en: 'Synthesize offline procedural SFX from game manifest', zh: '按游戏清单离线合成全部程序化 SFX' },
        cmd: 'audiogen --jobs jobs/arcade_game.json sfx --json',
      },
      {
        label: { en: 'Check audio job completion status', zh: '查看音频清单生成进度' },
        cmd: 'audiogen --jobs jobs/arcade_game.json status --json',
      },
      {
        label: { en: 'Install generated audio into engine asset directory', zh: '将生成的音频资产一键同步到游戏工程' },
        cmd: 'audiogen --jobs jobs/arcade_game.json install --json',
      },
    ],
    techStack: ['Rust', 'shine-rs', 'flacenc', 'symphonia', 'russh', 'rlit_cli'],
    outputs: ['MP3 / WAV / FLAC', '.pending.json State', 'JSON Envelope'],
  },
  {
    slug: 'gamereel',
    dir: 'gamereel',
    name: 'gamereel',
    binary: 'gamereel',
    version: '0.1.0',
    category: 'av',
    accent: 'gold',
    featured: true,
    installKind: 'source',
    installCmd: 'cd gamereel && cargo build --release',
    buildCmd: 'cd gamereel && cargo build --release',
    contractV1: false,
    platforms: ['Linux x86_64 (NVIDIA CUDA)'],
    engines: ['CUDA + NVENC', 'FFmpeg 7', 'Pluggable Game Protocols'],
    metric: { en: '1,113 fps · VMAF 97.48 · 0MB Leak', zh: '1,113 fps · VMAF 97.48 · 零显存泄漏' },
    tagline: {
      en: 'Render binary game protocol replays into TikTok / Reels short videos at 1,113 fps.',
      zh: '将二进制游戏协议回放高速渲染为抖音/Reels 短视频，RTX 3060 实测 1,113 fps。',
    },
    summary: {
      en: 'Production-hardened Rust + CUDA + NVENC + FFmpeg video farm for game replay clips. Validated on consumer RTX 3060 at 220 videos/minute (sub-300ms p99 latency at 1 worker), VMAF 97.48, 0 MB VRAM growth across 100 consecutive renders, and byte-deterministic z-ordering.',
      zh: '生产级 Rust + CUDA + NVENC + FFmpeg 游戏回放视频渲染管线。在消费级 RTX 3060 上实测可达 1,113 fps（每分钟 220 条视频）、单 worker p99 低于 300ms、VMAF 97.48、连续百次渲染 0 MB 显存增长且逐字节确定性。',
    },
    highlights: [
      {
        en: 'Measured 1,113 fps (2 workers) and sub-300 ms p99 latency (1 worker) on a $300 RTX 3060',
        zh: 'RTX 3060 实测双 worker 1,113 fps（220 视频/分钟），单 worker p99 < 300ms',
      },
      {
        en: '144-point VMAF calibrated encoding profiles (Fast, Balanced, TikTokHQ @ VMAF 97.48)',
        zh: '144 点 VMAF 网格标定画质档位（TikTokHQ 实测 VMAF 97.48）',
      },
      {
        en: '0 MB VRAM leak verified across 100 sequential GPU renders + SHA256 byte-deterministic output',
        zh: '百轮连续渲染 0 MB 显存增长验证，BTreeMap Z 序保证跨次输出逐字节一致',
      },
      {
        en: 'Pluggable game protocol crates via inventory::submit! self-registration (e.g. proto-puzzle, proto-bubble)',
        zh: '基于 inventory::submit! 自注册机制，轻松接入不同品类游戏协议插件',
      },
    ],
    commands: [
      {
        label: { en: 'Build full CUDA + FFmpeg replay renderer workspace', zh: '编译完整 CUDA + FFmpeg 回放渲染工作区' },
        cmd: 'cd gamereel && cargo build --release --workspace',
      },
      {
        label: { en: 'Run deterministic regression & VRAM safety suite', zh: '运行确定性回归与显存安全测试' },
        cmd: 'cd gamereel && cargo test --workspace',
      },
    ],
    techStack: ['Rust Workspace', 'NVIDIA CUDA', 'NVENC', 'FFmpeg 7', 'inventory'],
    outputs: ['MP4 (720×1080@30fps)', 'SHA256 Verified Clips'],
  },
  {
    slug: 'mpreview',
    dir: 'mpreview',
    name: 'mpreview',
    binary: 'Godot + blender_shot.py',
    version: '1.0',
    category: '3d',
    accent: 'magenta',
    installKind: 'godot',
    installCmd: 'Godot --path ./mpreview -- --model hero.glb',
    buildCmd: 'Godot --path ./mpreview --quit-after 200 -- --model hero.glb --shot out.png',
    contractV1: false,
    platforms: ['macOS', 'Linux (Display / xvfb)', 'Windows'],
    engines: ['Godot (gl_compatibility)', 'Blender'],
    metric: { en: 'Godot ⇄ Blender Camera Parity', zh: 'Godot ⇄ Blender 相机对齐验模' },
    tagline: {
      en: 'Interactive Godot 3D model previewer with matching Blender reference comparison shots.',
      zh: '基于 Godot 实际渲染器的 3D 模型预览器，支持与 Blender 相机参数精准对齐截图对比。',
    },
    summary: {
      en: 'Inspect GLB assets inside the actual Godot gl_compatibility game renderer instead of guessing from DCC viewports. Displays live mesh, triangle, bone, material, and skeleton-height stats, supports phone aspect overlays (405×720), and converts Blender-space cam.json for 1:1 visual regression shots.',
      zh: '直接在目标 Godot gl_compatibility 渲染器中检视 GLB 资产，实时面板展示面数、骨骼、材质、动画与骨架高度，支持手机画幅（405×720）与 Blender 坐标系 cam.json 自动换算，实现 1:1 渲染对比。',
    },
    highlights: [
      {
        en: 'Live Godot gl_compatibility viewport eliminates "looks different in engine" surprises',
        zh: '直接使用游戏内同款 Godot gl_compatibility 管线渲染，告别进引擎色差/法线踩坑',
      },
      {
        en: 'Automatic Blender-to-Godot camera coordinate conversion (x,y,z) → (x,z,-y) from shared cam.json',
        zh: '共享 cam.json 自动完成 Blender 到 Godot 坐标系转换，一键出同视角对比图',
      },
      {
        en: 'On-screen HUD reports file KB, meshes, tris, bones, materials, animation count, and skeleton span',
        zh: 'HUD 实时显示文件大小、网格、三角面、骨骼、材质、动画数量与身高跨度',
      },
      {
        en: 'Scriptable screenshot mode (--shot out.png) & reference overlay toggle (C key)',
        zh: '支持自动化出图（--shot）与按 C 键叠加参考图比对',
      },
    ],
    commands: [
      {
        label: { en: 'Open interactive Godot preview with phone aspect & reference', zh: '打开 Godot 交互预览（手机画幅 + 参考图对比）' },
        cmd: 'Godot --path ./mpreview -- --model hero.glb --phone 405x720 --compare ref.png',
      },
      {
        label: { en: 'Capture automated engine screenshot at frame 90', zh: '自动化截取第 90 帧引擎渲染图' },
        cmd: 'Godot --path ./mpreview --quit-after 200 -- --model hero.glb --anim idle --shot out.png --shot-frames 90',
      },
      {
        label: { en: 'Capture matching Blender baseline shot', zh: '用同一 cam.json 生成 Blender 对照基准图' },
        cmd: 'blender --background --python mpreview/blender_shot.py -- hero.glb ref.png mpreview/cam.json',
      },
    ],
    techStack: ['Godot 4', 'GDScript', 'gl_compatibility', 'Blender Python'],
    outputs: ['PNG Engine Shots', 'Blender Parity Reference', 'Interactive GLB HUD'],
  },
  {
    slug: 'deskpet',
    dir: 'deskpet',
    name: 'deskpet',
    binary: 'deskpet',
    version: '0.1.1',
    category: '3d',
    accent: 'magenta',
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/deskpet/install.sh | bash`,
    buildCmd: 'cargo build -p deskpet --release --features os-notify',
    contractV1: false,
    platforms: ['macOS arm64', 'Linux x86_64'],
    engines: ['Bevy 0.18', 'Spine (bevy_spine)', 'glTF / GLB'],
    metric: { en: 'Bevy 0.18 + Spine · Frameless', zh: 'Bevy 0.18 + Spine 透明置顶' },
    tagline: {
      en: 'Frameless transparent always-on-top 3D & Spine desktop mascot powered by Bevy.',
      zh: '基于 Bevy 0.18 + Spine 的无边框透明置顶 3D 桌面宠物。',
    },
    summary: {
      en: 'A lightweight Bevy 0.18 desktop companion resident in the macOS menu bar or system tray. Renders rigged 3D GLB characters or Spine animations over a click-through transparent window with cursor hit-testing, hot-swappable set_glb RPC, and a built-in procedural slime fallback.',
      zh: '常驻 macOS 菜单栏或系统托盘的轻量化 Bevy 0.18 桌面伙伴。支持无边框透明置顶渲染带骨骼动画的 3D GLB 或 Spine 角色，具备鼠标穿透碰撞检测、RPC 热切模型以及无资产时的内置程序化史莱姆回退。',
    },
    highlights: [
      {
        en: 'True transparent click-through overlay window with OS-global cursor hit-testing',
        zh: '真透明点击穿透窗口 + 系统级全局指针碰撞检测，不干扰正常开发工作',
      },
      {
        en: 'Supports rigged GLB animations, Spine skeletons (bevy_spine), and procedural slime fallback',
        zh: '兼容骨骼动画 GLB、Spine 骨骼动画（bevy_spine），无外部资产时回退程序化史莱姆',
      },
      {
        en: 'macOS Accessory mode hides Dock icon and lives cleanly in the menu bar tray',
        zh: 'macOS 原生 Accessory 模式隐藏 Dock 图标，优雅常驻顶部菜单栏',
      },
    ],
    commands: [
      {
        label: { en: 'Install pre-built binary via R2', zh: '通过 R2 一键安装预编译二进制' },
        cmd: `curl -fsSL ${R2_BASE}/deskpet/install.sh | bash`,
      },
      {
        label: { en: 'Build from repo root with OS notification support', zh: '从仓库根目录启用系统通知特性构建' },
        cmd: 'cargo build -p deskpet --release --features os-notify',
      },
    ],
    techStack: ['Rust', 'Bevy 0.18', 'bevy_spine', 'bevy_egui', 'bevy_tray_icon'],
    outputs: ['Transparent Desktop Mascot App'],
  },
  {
    slug: 'looplog',
    dir: 'looplog',
    name: 'looplog',
    binary: 'looplog',
    version: '0.2.0',
    category: 'debug',
    accent: 'emerald',
    featured: true,
    installKind: 'r2',
    installCmd: `curl -fsSL ${R2_BASE}/looplog/install.sh | bash`,
    buildCmd: 'cd looplog && cargo build --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['WeChat Mini-Game', 'Android logcat', 'Game Servers', 'AI Agents'],
    metric: { en: 'SQLite WAL · Multi-Column Timeline', zh: 'SQLite 本地回溯 · 多列时间轴' },
    tagline: {
      en: 'Local log intake & multi-column timeline debugger built for AI-assisted game & mini-game loops.',
      zh: '面向 AI 自主联调的本地日志摄入与多列时间轴调试器，专为小游戏与端游联调优化。',
    },
    summary: {
      en: 'Captures logs from WeChat Mini Program DevTools, Android adb logcat, SSH journald, nginx, or local processes into a 24-hour SQLite WAL store. Gives humans a synchronized multi-column web viewer and gives AI agents deterministic looplog list / grep / show --json queries for autonomous fix-and-rerun loops.',
      zh: '将微信小游戏/小程序开发者工具、Android logcat、远程 journald、nginx 与本地进程日志统一汇聚到 24 小时滚动的本地 SQLite WAL 数据库。既提供多列时间轴对齐 Web 视图给开发者，也为 AI Agent 提供 looplog list / grep / show --json 实现自主修 Bug 循环。',
    },
    highlights: [
      {
        en: 'Ships ready-to-use TypeScript SDK & WeChat Mini Program DevTools adapter for immediate game debugging',
        zh: '内置 TypeScript SDK 与微信小游戏/小程序适配器，几分钟接通 AI 自动读日志联调',
      },
      {
        en: 'Ingests HTTP NDJSON plus structured tails: adb logcat, SSH journald, nginx, files, and arbitrary commands',
        zh: '同时支持本地 HTTP NDJSON 推流与 adb logcat / SSH journald / nginx / 文件多源采集',
      },
      {
        en: 'Embedded multi-column timeline-aligned Web Viewer with lag badges, regex highlight & chromeless --open window',
        zh: '内置单页多列时间轴对齐视图，支持时钟偏差标记、正则高亮与无框窗口一键启动',
      },
      {
        en: 'Strict loopback-only security by default with 24-hour automatic retention cleanup',
        zh: '默认严格仅绑定 loopback 本地回环并自动 24 小时滚动清理，零运维负担',
      },
    ],
    commands: [
      {
        label: { en: 'Start loopback intake server + multi-column viewer', zh: '启动本地日志接收端与多列时间轴视图' },
        cmd: 'looplog serve & looplog view --open',
      },
      {
        label: { en: 'Tail Android device logcat into local SQLite store', zh: '实时采集 Android 真机 logcat 入库' },
        cmd: 'looplog tail --from logcat --tag android-client',
      },
      {
        label: { en: 'Query error logs as JSON inside an AI debug loop', zh: '在 AI 调试循环中按 JSON 检索异常日志' },
        cmd: 'looplog grep "ShaderError|NullRef" --json',
      },
    ],
    techStack: ['Rust', 'SQLite (WAL)', 'HTTP NDJSON', 'TypeScript SDK', 'rlit_cli'],
    outputs: ['SQLite 24h Log Store', 'Embedded Web Viewer', 'JSON Query Envelope'],
  },
  {
    slug: 'wasm-debugger',
    dir: 'wasm-debugger',
    name: 'wasm-debugger',
    binary: 'wasm-debugger',
    version: '0.1.0',
    category: 'debug',
    accent: 'emerald',
    featured: true,
    installKind: 'source',
    installCmd: 'cd wasm-debugger && cargo build --release',
    buildCmd: 'cd wasm-debugger && cargo build --release',
    contractV1: true,
    platforms: ['macOS arm64', 'Linux x86_64', 'Windows x86_64'],
    engines: ['WeChat Mini-Game', 'Godot WASM', 'r_lit / titan-wall', 'AI Agents'],
    metric: { en: '6 Subcommands · Native Brotli + Device QA', zh: '6 大子命令 · 原生 Brotli + 真机联调' },
    tagline: {
      en: 'Unified WASM & WeChat Mini-Game package release gate, log collector, smoke checker, and real-device debugger.',
      zh: 'WASM 与微信小游戏渠道包统一调试与真机验证单二进制，一站覆盖静态守门、日志采集、冒烟与真机预览。',
    },
    summary: {
      en: 'Consolidates scattered JS/Shell verification scripts into one pure-Rust rlit_cli v1 binary. Validates WeChat Mini-Game package structure, relative require() graphs, size budgets, native Brotli WASM game markers & Memory limits, Godot GDPC format-3 PCKs, hot-update CRC32 manifests, 9421 HTTP/LAN console logs, boot smoke chains, and WeChat DevTools real-device preview QR & [memprobe] diagnostics.',
      zh: '将原本散落的 JS/Shell 渠道包验证脚本全部收敛为单一纯 Rust 二进制（完整遵守 rlit_cli v1 契约）。内置微信小游戏壳与相对 require() 校验、主包/分包/首启体积红线、原生 Brotli 解压核验 WASM marker 与 Memory 上限、Godot GDPC format-3 PCK 去 GDExtension 校验、热更 manifest CRC32、9421 局域网日志收集、启动冒烟判定链，以及微信开发者工具真机体验二维码与 [memprobe] 内存红线诊断。',
    },
    highlights: [
      {
        en: 'Pure-Rust static release gate: 15 core shell files, relative require() scan, 4/30 MiB size limits & hot-update CRC32',
        zh: '纯 Rust 静态出货守门：15 项核心壳文件、相对 require() 扫描、4/30 MiB 体积红线与热更 CRC32 核验',
      },
      {
        en: 'Native Brotli decompression inspects WASM Memory section limits, prod-clean markers & Godot GDPC format-3 PCKs',
        zh: '原生 Brotli 解压校验 WASM Memory 上限、prod-clean 纯净度与 Godot GDPC format-3（防 rust.gdextension 泄漏）',
      },
      {
        en: 'Built-in 9421 HTTP log-server (--allow-lan for real devices) + boot-sliced smoke-check with [memprobe] verdicts',
        zh: '内置 9421 异步日志收集器（支持 --allow-lan 真机直推）与按末轮 boot 切片的启动冒烟及 [memprobe] 诊断',
      },
      {
        en: 'Drives WeChat DevTools CLI (preview QR artifact, clean reload, upload) and auto-registers 6 functions in titan-wall via __schema',
        zh: '直接驱动微信开发者工具生成真机体验码/干净重载/上传，并通过 __schema 自动向 titan-wall 注册 6 个标准工具函数',
      },
    ],
    commands: [
      {
        label: { en: 'Run full static release gate on a WeChat Mini-Game package', zh: '对微信小游戏渠道包执行全量静态出货守门' },
        cmd: 'wasm-debugger verify-package --pkg-dir ./channels/wx-minigame-zuma --game zuma --json',
      },
      {
        label: { en: 'Generate real-device preview QR & inspect [memprobe] heap peak', zh: '生成微信真机体验码并诊断真机 WASM 内存峰值' },
        cmd: 'wasm-debugger device-debug --action preview --project-dir ./channels/wx-minigame-zuma --qr-output ./qr.png --json',
      },
      {
        label: { en: 'Run boot & game-ready smoke check against 9421 log-server', zh: '对接 9421 日志收集器跑通启动与玩法终点冒烟判定' },
        cmd: 'wasm-debugger smoke-check --game zuma --port 9421 --json',
      },
    ],
    techStack: ['Rust 2024', 'brotli-decompressor', 'crc32fast', 'Tokio HTTP', 'rlit_cli'],
    outputs: ['JSON Verification Envelope', 'Real-Device Preview QR PNG', 'JSONL Device Logs', '[memprobe] Diagnostics'],
  },
];

export const FLAGSHIP_INSTALL_SLUGS = [
  'mj_atlas',
  'ui-trim',
  'textexture',
  'img_resize',
  'maquette',
  'looplog',
] as const;

export function getToolBySlug(slug: string): GameTool | undefined {
  return GAME_TOOLS.find((t) => t.slug === slug);
}

export const EXIT_CODES = [
  { code: 0, kind: 'ok', en: 'Success — output & artifacts verified', zh: '成功 — 结果与 artifacts 已校验' },
  { code: 1, kind: 'runtime', en: 'Unexpected runtime / internal error', zh: '运行期意外错误' },
  { code: 2, kind: 'usage', en: 'Invalid CLI flags or argument combination', zh: '参数或选项组合不合法' },
  { code: 3, kind: 'input', en: 'Missing/corrupt input asset or verify mismatch', zh: '输入资产缺失/损坏或校验不一致' },
  { code: 4, kind: 'external', en: 'External service, network, or auth failure', zh: '外部服务、网络或鉴权失败' },
  { code: 5, kind: 'partial', en: 'Batch partial failure (full item data still returned)', zh: '批处理部分失败（仍返回完整逐项结果）' },
] as const;
