---
name: maquette
description: Create, modify, lint, preview (4-view CPU PNG), and export stylized low-poly 3D game assets (.glb/.gltf/.maq) in milliseconds using Maquette (zero-Bevy pure-Rust headless CLI & MCP server). Use whenever generating voxel/kit/low-poly game props with Toon outlines and optional AI textures.
---

# Maquette — AI-First Stylized 3D Asset Skill

Maquette (`v0.8.0`) is a lightweight (~4.0 MB) pure-Rust headless 3D low-poly asset generator and universal `.glb` game-finishing pipeline with a Bevy GUI companion. It compiles a compact declarative modeling language (`Maq-Script`, ~40–100 tokens/asset) into strictly verified watertight `.glb` models with baked Toon inverted-hull outlines, real UVs, and 4-view studio PNG previews in **< 10 ms** with zero GPU.

### Option C — Universal GLB Polishing & Forma Dual-Engine Bridge
```bash
# Polish ANY external .glb (Forma, Meshy, Blender, Quaternius) into game-ready Toon .glb (zero Blender)
maquette-cli polish raw.glb -o game_ready.glb --height 1.5 --max-tex 128 --posterize 5 --collision --render quad.png

# Auto-route Maq-Script (native) or Forma-Pipe (isolated external `forma` subprocess) -> `polish`
maquette-cli bridge --height 1.2 --collision -o prop.glb --render prop.png <<'EOF'
flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))
EOF
```

## 1. Interfaces

### Option A — MCP Server (iterative sessions, 4 tools / ~650 tokens)
```json
{
  "mcpServers": {
    "maquette": {
      "command": "maquette-cli",
      "args": ["mcp"]
    }
  }
}
```
- `eval` — Run transactional `Maq-Script` (`strict: true` auto-rolls back on error/warning). Pass `out: ["asset.glb", "preview.png", "asset.maq"]` to build, lint, render 4-view PNG, and export in **1 turn**.
- `inspect` — Read current scene invariants without mutating state, or pass `{ "topic": "spec" }` to load the full language reference.
- `tx` — O(1) `Arc` CoW state control: `checkpoint`, `rollback`, `undo`, `reset`.
- `export` — Batched export to `.glb`, `.gltf`, `.maq`, or 4-view `.png`.

### Option B — Single-Shot CLI
```bash
maquette-cli spec                                          # ~380-token Maq-Script reference
maquette-cli eval --strict --maq out.maq --out out.glb --render preview.png <<'EOF'
canvas 12 12
pal grass=#4d8c4a trunk=#6e4526 leaf=#2f7a3e top=#4ba351
cyl 6 6 r=3 h=1 c=grass
pillar 6 6 h=5 c=trunk shape=cyl
cyl 6 6 r=3 y0=4 h=2 c=leaf
cyl 6 6 r=2 y0=6 h=2 c=top
EOF
maquette-cli lint --strict --json out.maq                  # Layer A topology & game-asset lint
maquette-cli render --view quad --outline out.maq -o preview.png
```

## 2. Best Practices
- **Use 3D intervals (`y0=`, `cut ... y0= h=`)** for overhangs, tree canopies, doorways, and open bridge arches so models stay grounded and 3D-connected (`C=1`).
- **Use primitives (`shape=cube|sphere|cyl|cone|wedge`, `rot=0..3|n|e|s|w`)** for roofs, trunks, towers, barrels, and organic crowns.
- **Avoid diagonal checkerboard pinches** (two cubes touching only on an edge) — `lint --strict` catches `NON_MANIFOLD` immediately.
- **Verify in 1 turn**: check `OK | WT=ok NM=0 B=0 C=1` and inspect the 4-view `quad` PNG before delivery.
