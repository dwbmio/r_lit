//! Maquette headless core.
//!
//! Everything reachable from this crate root is **window-free**: no
//! `bevy_egui`, no `bevy_panorbit_camera`, no `rfd`, no `wgpu`
//! device setup. The CLI binary (`maquette-cli`) links against this
//! lib only; the GUI binary (`maquette`) links against this lib *plus*
//! the windowing stack defined in `src/main.rs`.
//!
//! See `docs/COST_AWARENESS.md` §The Headless Invariant for
//! the rules that govern what belongs here vs. in the GUI binary.
//!
//! ## Module map
//!
//! - [`color`]   — zero-dependency sRGB / linear color type (bridges to Bevy under `gui`).
//! - [`dsl`]     — declarative AI-first `Maq-Script` modeling language & transactional evaluator.
//! - [`grid`]    — 2D canvas data model + fixed palette.
//! - [`lint`]    — deterministic Layer A mesh/grid quality gate & compact observation.
//! - [`mcp`]     — zero-dependency stdio JSON-RPC 2.0 MCP server (4 tools, `Arc` CoW snapshots).
//! - [`mesher`]  — implicit 3D voxel grid → triangle-list builder.
//! - [`project`] — `.maq` project file format, serde, load/save.
//! - [`export`]  — glTF 2.0 / GLB writer + inverted-hull outline
//!   baker. This is the single source of truth for what Maquette
//!   emits, shared by the GUI's `File → Export` flow and the CLI's
//!   `maquette-cli export` verb.
//! - [`render`]  — pure-CPU isometric rasterizer that turns a
//!   grid+palette into an RGBA buffer / PNG file. Used by
//!   `maquette-cli render` to produce preview thumbnails in CI
//!   without a GPU.
//! - [`palette_io`] — portable `colors.json` reader/writer for
//!   sharing palettes across projects.
//! - [`texture_meta`] — per-palette-slot texture metadata
//!   (`override_hint`, `texture: TextureHandle`) and project-wide
//!   `TexturePrefs`. Introduced in schema v4 (v0.10 C).
//! - [`block_meta`] — block-level metadata (`BlockMeta`),
//!   provider trait, built-in 12-block `LocalProvider`, and
//!   `hfrog::HfrogProvider` (HTTP client for the artifact server,
//!   default `https://hfrog.gamesci-lite.com`, override via
//!   `MAQUETTE_HFROG_BASE_URL`). Introduced alongside the v0.10 D
//!   AI texture pipeline.

#[cfg(not(target_arch = "wasm32"))]
pub mod block_meta;
#[cfg(not(target_arch = "wasm32"))]
pub mod bridge;
pub mod color;
pub mod dsl;
pub mod export;
pub mod grid;
pub mod lint;
#[cfg(not(target_arch = "wasm32"))]
pub mod mcp;
pub mod mesher;
pub mod palette_io;
pub mod polish;
pub mod project;
pub mod render;
#[cfg(not(target_arch = "wasm32"))]
pub mod texgen;
pub mod texture_meta;
