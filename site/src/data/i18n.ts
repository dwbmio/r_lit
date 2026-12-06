export type Locale = 'en' | 'zh';

export interface LocalizedText {
  en: string;
  zh: string;
}

export function pick(text: LocalizedText, locale: Locale): string {
  return locale === 'zh' ? text.zh : text.en;
}

export function localePath(path: string, locale: Locale): string {
  const clean = path.startsWith('/') ? path : `/${path}`;
  if (locale === 'zh') {
    return clean === '/' ? '/zh/' : `/zh${clean}`;
  }
  return clean;
}

export function switchLocalePath(currentPathname: string, target: Locale): string {
  const normalized = currentPathname.endsWith('/') ? currentPathname : `${currentPathname}/`;
  const withoutZh = normalized.startsWith('/zh/')
    ? normalized.slice(3)
    : normalized === '/zh'
      ? '/'
      : normalized;
  return localePath(withoutZh, target);
}

export const UI = {
  brandTag: {
    en: 'GAME DEV RUST BINARIES',
    zh: '游戏开发 RUST 二进制工具集',
  },
  nav: {
    tools: { en: 'Tools', zh: '工具集' },
    pipeline: { en: 'Pipeline', zh: '管线' },
    contract: { en: 'AI Contract', zh: 'AI 契约' },
    llms: { en: 'llms.txt', zh: 'llms.txt' },
    github: { en: 'GitHub', zh: 'GitHub' },
  },
  hero: {
    badge: {
      en: 'ZERO RUNTIME · PURE RUST · ENGINE-READY',
      zh: '零运行时依赖 · 纯 RUST · 引擎即用',
    },
    titleLine1: {
      en: 'Ship Game Assets at',
      zh: '用纯 Rust 二进制',
    },
    titleAccent: {
      en: 'Native Frame Speed.',
      zh: '跑满游戏研发管线。',
    },
    subtitle: {
      en: 'A lean suite of standalone Rust binaries crafted for game development: sprite atlases, AI UI cleanup, low-poly 3D forging, procedural SFX, 1,113 fps replay rendering, and deterministic AI debug loops.',
      zh: '专为游戏开发打造的轻量级 Rust 独立二进制套件：精灵图集打包、AI UI 裁边清洗、Low-Poly 3D 建模、程序化音效合成、1,113 fps 协议回放渲染与确定性 AI 调试闭环。',
    },
    ctaExplore: {
      en: 'Explore 11 Game Tools',
      zh: '浏览 11 款游戏工具',
    },
    ctaContract: {
      en: 'AI --json Contract',
      zh: '查看 --json 契约',
    },
    stats: [
      { value: '11', label: { en: 'Game-Dev Binaries', zh: '游戏专项工具' } },
      { value: '1,113 fps', label: { en: 'RTX 3060 Replay Render', zh: 'RTX 3060 回放渲染' } },
      { value: '--json', label: { en: 'Unified Agent Contract', zh: '统一 Agent 调用契约' } },
      { value: '0ms GC', label: { en: 'Single-File Native Rust', zh: '单文件原生无 GC' } },
    ],
  },
  quickInstall: {
    label: { en: 'ONE-LINE INSTALL (R2 CDN)', zh: '一键安装（R2 分发）' },
    platforms: { en: 'macOS arm64 · Linux x86_64 · Windows', zh: 'macOS arm64 · Linux x86_64 · Windows' },
    copy: { en: 'Copy', zh: '复制' },
    copied: { en: 'Copied!', zh: '已复制' },
  },
  stage: {
    eyebrow: { en: 'INTERACTIVE ENGINE VIEWPORT', zh: '交互式游戏管线视口' },
    hint: { en: 'Click tabs to inspect live Rust game-pipeline output', zh: '切换标签实时预览各游戏工具的核心能力' },
  },
  pillars: {
    eyebrow: { en: 'BUILT FOR GAME PRODUCTION', zh: '专为游戏生产管线设计' },
    title: { en: 'From Raw Art to Engine Frame — Without Bloat', zh: '从原始素材到引擎上屏，零臃肿一步到位' },
    items: [
      {
        code: '01 / 2D & UI',
        title: { en: 'Sprite, UI & Texture Ops', zh: '2D 精灵、UI 与贴图管线' },
        desc: {
          en: 'Pack UV-stable polygon atlases for Godot, strip AI checkerboards & red crop lines, bake BMFont art-text, and optimize per-channel textures offline.',
          zh: 'UV 稳定的多边形图集打包与 Godot SDK、一键清除 AI 伪透明棋盘格与红线、艺术字与 BMFont 烘焙、按引擎/渠道配置离线压缩贴图。',
        },
        tools: ['mj_atlas', 'ui-trim', 'textexture', 'img_resize'],
      },
      {
        code: '02 / 3D & ENGINE',
        title: { en: 'Low-Poly 3D & Live Preview', zh: '3D 建模、预览与引擎桌面端' },
        desc: {
          en: 'Forge modular low-poly kits in Bevy or headless CI, verify GLB rigs directly inside Godot with Blender-matched cameras, or run Spine desktop mascots.',
          zh: '在 Bevy GUI 或无头 CLI 中搭建 Low-Poly 模块导出 GLB/精灵，在 Godot 实时渲染器里对照 Blender 相机验模，或运行 Bevy + Spine 桌面端。',
        },
        tools: ['maquette', 'mpreview', 'deskpet'],
      },
      {
        code: '03 / AUDIO & REPLAY',
        title: { en: 'SFX Synth & 1000+ FPS Video', zh: '程序化音效与千帧级回放渲染' },
        desc: {
          en: 'Synthesize procedural SFX and encode MP3/WAV/FLAC in pure Rust, or render binary game protocol replays to TikTok-grade video at 1,113 fps.',
          zh: '纯 Rust 离线合成游戏 SFX 并编码 MP3/WAV/FLAC，或用 CUDA + NVENC 将游戏协议回放以 1,113 fps 渲染成高画质短视频。',
        },
        tools: ['audiogen', 'gamereel'],
      },
      {
        code: '04 / AI LOOP',
        title: { en: 'Deterministic Agent Tooling', zh: '确定性 AI Agent 调试与契约' },
        desc: {
          en: 'Every CLI speaks crates/rlit_cli v1: single JSON envelope, __schema introspection, exit codes 0-5, sidecar <output>.log, plus looplog & wasm-debugger for WeChat mini-game real-device debug loops.',
          zh: '所有 CLI 遵循 crates/rlit_cli v1：单 JSON 信封、__schema 自省、0-5 退出码、<output>.log 边车日志，配合 looplog 与 wasm-debugger 跑通小游戏真机与 AI 自主联调。',
        },
        tools: ['looplog', 'wasm-debugger'],
      },
    ],
  },
  catalog: {
    eyebrow: { en: 'GAME-DEV BINARY CATALOG', zh: '游戏开发二进制目录' },
    title: { en: 'Pick the Exact Binary Your Pipeline Needs', zh: '按需取用，每个工具都是独立二进制' },
    subtitle: {
      en: 'Each crate compiles standalone with zero shared runtime bloat. Filter by pipeline stage or search by engine, format, or capability.',
      zh: '每个目录都是独立 Cargo crate，无共享运行时负担。按管线阶段筛选，或直接搜索引擎、格式与能力关键词。',
    },
    searchPlaceholder: { en: 'Filter by tool, engine (Godot, Bevy, CUDA, PNG)...', zh: '搜索工具名、引擎（Godot / Bevy / CUDA / PNG）...' },
    all: { en: 'All', zh: '全部' },
    empty: { en: 'No matching game-dev binary found.', zh: '没有匹配的游戏开发工具。' },
    details: { en: 'Docs & CLI', zh: '文档与命令' },
    installR2: { en: 'R2 Binary', zh: 'R2 预编译' },
    installSource: { en: 'Build Source', zh: '源码构建' },
    installGodot: { en: 'Godot Project', zh: 'Godot 工程' },
  },
  contractSection: {
    eyebrow: { en: 'MACHINE-FIRST BY DESIGN', zh: '天生面向机器与 AI Agent' },
    title: { en: 'No Bundled AI. 100% Agent-Controllable.', zh: '不捆绑黑盒 AI，100% 确定性可控。' },
    subtitle: {
      en: 'Like Pimalaya for PIM, R_LIT ships predictable schemas instead of opaque wrappers — purpose-built so Claude Code, Codex, CI runners, and Godot/Unity scripts drive game asset pipelines without parsing brittle terminal output.',
      zh: '如同面向游戏管线的极简工具哲学：不内置臃肿 AI，而是通过统一的 --json 信封、__schema 能力声明与退出码契约，让 AI Agent、CI 与引擎脚本精准驱动每一个游戏工具。',
    },
    cta: { en: 'Read Full Contract v1 Spec', zh: '查看完整 Contract v1 规范' },
  },
  toolDetail: {
    back: { en: '← Back to all game tools', zh: '← 返回全部游戏工具' },
    installTitle: { en: 'Install & Build', zh: '安装与构建' },
    commandsTitle: { en: 'Common CLI Workflows', zh: '常用命令行示例' },
    highlightsTitle: { en: 'Game-Dev Capabilities', zh: '游戏开发核心特性' },
    specsTitle: { en: 'Technical Specs', zh: '技术规格' },
    sourceBtn: { en: 'View Source on GitHub', zh: 'GitHub 源码' },
    llmsBtn: { en: 'Read llms.txt', zh: '查看 llms.txt' },
    hfrogBtn: { en: 'HFrog Release API', zh: 'HFrog 制品元数据' },
    contractBadge: { en: 'rlit_cli Contract v1 (--json & __schema)', zh: '已接入 rlit_cli 契约 v1（--json 与 __schema）' },
    prevTool: { en: 'Previous Tool', zh: '上一个工具' },
    nextTool: { en: 'Next Tool', zh: '下一个工具' },
  },
  footer: {
    tagline: {
      en: 'Independent, deterministic Rust binaries & engine utilities built for real game production.',
      zh: '为真实游戏生产管线打造的独立、确定性 Rust 二进制与引擎工具集。',
    },
    colTools: { en: 'Flagship Tools', zh: '核心工具' },
    colPipeline: { en: 'Resources', zh: '资源与规范' },
    colDist: { en: 'Distribution', zh: '分发通道' },
    copyright: {
      en: 'R_LIT Game-Dev Suite · Built with Astro + SolidJS · Zero external font/CDN bloat.',
      zh: 'R_LIT 游戏开发工具集 · 基于 Astro + SolidJS 静态预渲染 · 零外部字体与 CDN 阻塞。',
    },
  },
} as const;
