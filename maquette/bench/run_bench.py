#!/usr/bin/env python3
"""Maquette 16-Asset Dual-Track Benchmark Suite (v0.8.0).

Track 1 (10 assets): Stylized low-poly game assets via native `maquette-cli eval`
  (strict Layer A lint + .maq + .glb with Toon outline + 512x512 4-view quad PNG).
Track 2 (6 hard-surface props): Dual-engine `maquette-cli bridge` + `polish` pipeline
  (auto-detects `Forma-Pipe` -> invokes real `forma`/`npx forma-3d` if installed, or an
   isolated test shim when offline -> pure-Rust `polish` normalization + smooth-normal
   Toon outline + UCX_Collision + 512x512 4-view quad PNG).
"""

import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / "maquette-cli"

TRACK1_MAQUETTE = {
    "01_cottage": """canvas 12 12
meta "cozy timber low-poly cottage"
pal grass=#4d8c4a wall=#e8dcc8 roof=#b84a39 wood=#6b4423
fill 0 0 12 12 h=1 c=grass
wall 2 2 8 8 h=4 c=wall
cut 5 9 2 1 y0=1 h=2
box 2 2 8 1 y0=4 h=2 c=roof shape=wedge rot=s
box 2 9 8 1 y0=4 h=2 c=roof shape=wedge rot=n
box 2 3 8 6 y0=4 h=2 c=roof
box 3 4 6 4 y0=6 h=1 c=roof
pillar 8 4 y0=4 h=4 c=wood""",
    "02_chest": """canvas 10 8
meta "banded wooden treasure chest"
pal wood=#7c4d2b band=#4a4e57 gold=#e0b83a
box 1 1 8 6 h=4 c=wood
box 1 2 8 1 h=5 c=band
box 1 5 8 1 h=5 c=band
box 4 1 2 1 h=3 c=gold""",
    "03_oak_tree": """canvas 12 12
meta "stylized oak tree with overhanging canopy"
pal grass=#4d8c4a trunk=#6e4526 leaf=#2f7a3e top=#4ba351
cyl 6 6 r=3 h=1 c=grass
pillar 6 6 h=5 c=trunk shape=cyl
cyl 6 6 r=3 y0=4 h=2 c=leaf
cyl 6 6 r=2 y0=6 h=2 c=top""",
    "04_streetlamp": """canvas 8 8
meta "medieval iron streetlamp with hanging lantern"
pal base=#4c525c iron=#2e3238 glow=#ffd866
box 3 3 2 2 h=1 c=base
pillar 4 4 y0=1 h=7 c=iron shape=cyl
box 4 4 3 1 y0=7 h=1 c=iron
pillar 6 4 y0=5 h=2 c=glow shape=sphere""",
    "05_arch_bridge": """canvas 14 8
meta "stone arch bridge with open tunnel"
pal stone=#8a8f98 rail=#5e636b
box 2 2 10 4 h=4 c=stone
cut 5 2 4 4 y0=0 h=3
box 2 2 10 1 y0=4 h=1 c=rail
mirror z""",
    "06_wood_table": """canvas 10 8
meta "tavern wooden table with four legs"
pal wood=#7d4f2c top=#9c663b
pillar 2 2 h=3 c=wood
mirror x; mirror z
box 2 2 6 4 y0=3 h=1 c=top""",
    "07_stone_gate": """canvas 12 8
meta "fortified stone archway gate"
pal stone=#7f858e cap=#525760
box 2 2 8 4 h=7 c=stone
cut 4 2 4 4 y0=0 h=5
box 1 2 10 4 y0=7 h=1 c=cap""",
    "08_broadsword": """canvas 12 6
meta "low-poly knight broadsword on pedestal"
pal base=#4a4e57 grip=#6e4526 gold=#e0b83a blade=#cbd3de
box 5 2 2 2 h=1 c=base
pillar 6 3 y0=1 h=2 c=grip shape=cyl
box 4 3 5 1 y0=3 h=1 c=gold
box 6 3 1 1 y0=4 h=5 c=blade
pillar 6 3 y0=9 h=2 c=blade shape=cone""",
    "09_campfire": """canvas 10 10
meta "ringed stone campfire with glowing embers"
pal stone=#747a82 log=#6b4423 fire=#ff7b29 tip=#ffd84d
cyl 5 5 r=3 h=1 c=stone
cut 4 4 3 3
box 4 5 3 1 h=1 c=log
box 5 4 1 3 h=1 c=log
pillar 5 5 y0=1 h=2 c=fire shape=cone
pillar 5 5 y0=3 h=1 c=tip shape=sphere""",
    "10_watchtower": """canvas 10 10
meta "stone medieval watchtower with peaked spire"
pal stone=#7e848d cap=#4d535c roof=#9e3b33
box 1 1 8 8 h=2 c=stone
wall 2 2 6 6 h=8 c=stone
pillar 2 2 y0=8 h=1 c=cap
mirror x; mirror z
box 2 2 6 6 y0=8 h=1 c=roof
pillar 5 5 y0=9 h=3 c=roof shape=cone""",
}

TRACK2_HARDSURFACE = {
    "11_anvil": (
        "anvil = box(1.6, 0.8, 0.3, z0=0) | add(box(0.8, 0.5, 0.5, z0=0.28)) | add(box(2.0, 0.7, 0.45, z0=0.75))",
        "canvas 10 6\npal iron=#484e57\nbox 2 1 6 4 h=1 c=iron\nbox 3 2 4 2 y0=1 h=2 c=iron\nbox 1 1 8 4 y0=3 h=2 c=iron",
    ),
    "12_gear_prop": (
        "g = gear(16, module=0.15, h=0.4, bore=0.4) | mat(\"brass\", color=(0.82, 0.65, 0.25))",
        "canvas 10 10\npal brass=#d1a640\ncyl 5 5 r=3 h=2 c=brass\ncut 5 5 1 1",
    ),
    "13_signpost": (
        "post = cyl(0.12, 2.2, z0=0) | add(box(1.1, 0.08, 0.35, at=(0.35, 0, 1.8)))",
        "canvas 8 6\npal wood=#7c4d2b\npillar 3 3 h=8 c=wood shape=cyl\nbox 3 3 4 1 y0=6 h=2 c=wood",
    ),
    "14_tankard": (
        "_body = cyl(0.45, 1.0, z0=0) | shell(0.08, open_top=true)\nmug = _body | add(arc_tube(center=(0.43,0,0.5), rx=0.24, rz=0.26, start=-85, end=85, r=0.06))",
        "canvas 8 8\npal oak=#8c5a32\npillar 3 3 h=4 c=oak shape=cyl\nbox 4 3 2 1 y0=1 h=2 c=oak",
    ),
    "15_lock_clasp": (
        "clasp = box(1.2, 0.2, 1.8, z0=0) | bevel(vertical, 0.1) | cut(cyl(0.2, 0.6, axis=y, at=(0,0,0.9)))",
        "canvas 8 6\npal gold=#e0b83a\nbox 2 2 4 2 h=6 c=gold\ncut 3 2 2 2 y0=2 h=2",
    ),
    "16_column_arch": (
        "arch = box(3.0, 1.0, 3.0, z0=0) | cut(box(1.6, 2.0, 2.0, z0=-0.1))",
        "canvas 10 6\npal marble=#dfe2e8\nbox 2 2 6 2 h=7 c=marble\ncut 4 2 2 2 y0=0 h=5",
    ),
}


def make_offline_forma_shim(tmp_dir: str) -> Path:
    """Create a tiny offline shim that maps Track 2 Forma-Pipe prompts to raw GLBs
    so the full isolated-subprocess -> polish pipeline is verified even without
    `forma` installed on PATH."""
    shim = Path(tmp_dir) / "forma-shim"
    mapping = {fp.strip(): mqs for fp, mqs in TRACK2_HARDSURFACE.values()}
    map_file = Path(tmp_dir) / "shim_map.json"
    map_file.write_text(json.dumps(mapping))
    shim.write_text(
        f"""#!/usr/bin/env python3
import json, subprocess, sys
out = None
args = sys.argv[1:]
for i, a in enumerate(args):
    if a == "--out" and i + 1 < len(args):
        out = args[i + 1]
src = sys.stdin.read().strip()
mp = json.loads(open({str(map_file)!r}).read())
mqs = mp.get(src, "canvas 6 6\\npal s=#888888\\nbox 1 1 4 4 h=3 c=s\\n")
subprocess.run([{str(CLI)!r}, "eval", "--no-outline", "--out", out], input=mqs, text=True, check=True)
"""
    )
    shim.chmod(shim.stat().st_mode | stat.S_IEXEC)
    return shim


def main() -> int:
    if not CLI.exists():
        print(f"Missing release CLI: {CLI}", file=sys.stderr)
        return 1

    # 1. Measure MCP schema size
    mcp_in = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}) + "\n"
    mcp_res = subprocess.run([str(CLI), "mcp"], input=mcp_in, text=True, capture_output=True, check=True)
    tools_obj = json.loads(mcp_res.stdout.splitlines()[0])["result"]
    schema_bytes = len(json.dumps(tools_obj, separators=(",", ":")))
    schema_tok_est = round(schema_bytes / 4)

    rows = []
    real_forma = shutil.which("forma")
    forma_mode = "live_forma" if real_forma else "offline_shim"

    with tempfile.TemporaryDirectory() as td:
        subprocess.run([str(CLI), "spec"], check=True, stdout=subprocess.DEVNULL)

        # Track 1: 10 Native Maquette Stylized Low-Poly Assets
        for name, src in TRACK1_MAQUETTE.items():
            maq = os.path.join(td, f"{name}.maq")
            glb = os.path.join(td, f"{name}.glb")
            png = os.path.join(td, f"{name}.png")
            t0 = time.perf_counter()
            res = subprocess.run(
                [str(CLI), "eval", "--strict", "--json", "--maq", maq, "--out", glb, "--render", png],
                input=src,
                text=True,
                capture_output=True,
            )
            dt_ms = (time.perf_counter() - t0) * 1000.0
            passed = res.returncode == 0
            env = json.loads(res.stdout) if res.stdout.strip().startswith("{") else {}
            lint = (env.get("data") or {}).get("lint") or {}
            tok_est = max(len(src.split()), round(len(src) / 4))
            rows.append({
                "track": "maquette_native",
                "name": name,
                "passed": passed,
                "ms": round(dt_ms, 2),
                "approx_tokens": tok_est,
                "watertight": lint.get("mesh", {}).get("watertight", False),
                "non_manifold": lint.get("mesh", {}).get("non_manifold_edges", -1),
                "compact": lint.get("compact", res.stderr.strip()),
            })

        # Track 2: 6 Hard-Surface Props through `bridge` (Forma subprocess -> polish)
        forma_bin = Path(real_forma) if real_forma else make_offline_forma_shim(td)
        for name, (forma_src, _fallback) in TRACK2_HARDSURFACE.items():
            glb = os.path.join(td, f"{name}.glb")
            png = os.path.join(td, f"{name}.png")
            t0 = time.perf_counter()
            res = subprocess.run(
                [
                    str(CLI),
                    "bridge",
                    "--engine", "auto",
                    "--forma-bin", str(forma_bin),
                    "--height", "1.2",
                    "--collision",
                    "--json",
                    "-o", glb,
                    "--render", png,
                ],
                input=forma_src,
                text=True,
                capture_output=True,
            )
            dt_ms = (time.perf_counter() - t0) * 1000.0
            passed = res.returncode == 0
            env = json.loads(res.stdout) if res.stdout.strip().startswith("{") else {}
            data = env.get("data") or {}
            pol = data.get("polish") or {}
            inv = pol.get("invariants") or {}
            tok_est = max(len(forma_src.split()), round(len(forma_src) / 4))
            rows.append({
                "track": f"forma_bridge({forma_mode})",
                "name": name,
                "passed": passed and data.get("engine") == "forma" and pol.get("outline_baked", False),
                "ms": round(dt_ms, 2),
                "approx_tokens": tok_est,
                "watertight": inv.get("watertight", False),
                "non_manifold": inv.get("non_manifold_edges", -1),
                "compact": pol.get("compact", (env.get("error") or {}).get("message", res.stderr.strip())),
            })

    passed_n = sum(1 for r in rows if r["passed"])
    t1_ms = sorted(r["ms"] for r in rows if r["track"] == "maquette_native")
    t2_ms = sorted(r["ms"] for r in rows if r["track"].startswith("forma_bridge"))
    tok_sorted = sorted(r["approx_tokens"] for r in rows)

    summary = {
        "version": "0.8.0",
        "cli_bytes": CLI.stat().st_size,
        "mcp_tools": len(tools_obj["tools"]),
        "mcp_schema_bytes": schema_bytes,
        "mcp_schema_approx_tokens": schema_tok_est,
        "forma_track_mode": forma_mode,
        "tasks_passed": passed_n,
        "tasks_total": len(rows),
        "track1_median_ms": t1_ms[len(t1_ms) // 2],
        "track2_median_ms": t2_ms[len(t2_ms) // 2],
        "median_tokens": tok_sorted[len(tok_sorted) // 2],
        "tasks": rows,
    }
    out_path = ROOT / "bench" / "results_v08.json"
    out_path.write_text(json.dumps(summary, indent=2) + "\n")

    print(f"MCP schema: {summary['mcp_tools']} tools, {schema_bytes} B (~{schema_tok_est} tok) | Track 2 mode: {forma_mode}")
    for r in rows:
        mark = "PASS" if r["passed"] else "FAIL"
        print(f"  [{mark}] {r['name']:15s} ({r['track'][:12]:12s}) | {r['ms']:5.2f} ms | ~{r['approx_tokens']:2d} tok | {r['compact']}")
    print(
        f"TOTAL: {passed_n}/{len(rows)} PASS | Track1 median={summary['track1_median_ms']:.2f} ms | "
        f"Track2 median={summary['track2_median_ms']:.2f} ms | median_tok=~{summary['median_tokens']}"
    )
    return 0 if passed_n == len(rows) else 1


if __name__ == "__main__":
    sys.exit(main())
