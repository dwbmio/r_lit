# Cross-Engine Export Validation Matrix (`v0.9.0`)

Automated & manual verification checklist confirming every `.glb` emitted by
`maquette-cli eval`, `maquette-cli export`, `maquette-cli polish`, and
`maquette-cli bridge` opens cleanly across **Godot 4**, **Unity (URP)**,
**Blender 4/5**, and **`mpreview`**.

## 1. Automated Invariants (Verified on Every CI Run)

| Check | Verifier | Requirement |
|---|---|---|
| Binary glTF 2.0 container | `gltf::import` (`tests/cli.rs`) | Magic `glTF`, v2, aligned JSON/BIN chunks, zero schema errors |
| Attributes | `gltf::Semantic` | `POSITION` (with `min`/`max`), `NORMAL`, `TEXCOORD_0` on all body primitives |
| Manifold & watertightness | `maquette::lint` | `WT=ok NM=0 B=0`, consistent CCW outward winding, `0` NaNs, `0` degenerate tris |
| Grounding & pivot | `polish` / `export` | `min_y == 0.0`, XZ centered at `(0, 0)`, right-handed Y-up |
| Stylized Toon outline | `Body_outline` node | Smooth-normal inverted hull, reversed winding, unlit flat outline color |
| Embedded textures | `gltf::import` images | Valid PNG buffer views, `KHR_materials_unlit`, optional `--max-tex` / `--posterize` |
| Collision hull | `UCX_Collision` node | Closed 12-triangle AABB hull when `--collision` is enabled |
| Visual regression | `maquette-cli render --view quad --outline` | Deterministic 4-view studio PNG (`ISO / FRONT / RIGHT / TOP`) |

## 2. Target Engine Import Checklist

| Engine | Import Path | Expected Result | Companion Guide |
|---|---|---|---|
| **Godot 4** (`mpreview`) | Drag `.glb` or `GLTFDocument::append_from_file` | Stands upright (`rot-x 0`), `KHR_materials_unlit` matte shading, `Body_outline` renders black silhouette with zero custom shader; `mpreview --model out.glb --shot shot.png` | [`godot.md`](godot.md) |
| **Unity (URP)** | Drop `.glb` via glTFast / UnityGLTF | Unlit material + `TEXCOORD_0` UVs + `Body_outline` backface-culled silhouette | [`unity.md`](unity.md) |
| **Blender** | `File -> Import -> glTF 2.0 (.glb)` | Clean `Body` + `Body_outline` (+ optional `UCX_Collision`) hierarchy, grounded at `Z=0` in Blender Z-up | [`blender.md`](blender.md) |

## 3. Reproducible Verification Commands

```bash
# 1. Run full 16-asset dual-track benchmark (10 native Maquette + 6 Forma-bridge/polish)
cd maquette && python3 bench/run_bench.py

# 2. Build opt-in zero-import WASM binary and check size budget (<= 1 MB)
cd maquette/wasm && cargo build --target wasm32-unknown-unknown --release
ls -lh target/wasm32-unknown-unknown/release/maquette_wasm.wasm

# 3. Optional Godot visual verification via sibling `mpreview`
Godot --path ../mpreview --quit-after 120 -- --model /tmp/cottage.glb --shot /tmp/godot_shot.png
```
