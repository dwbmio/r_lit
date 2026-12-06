# R_LIT Game-Dev Website (`site/`)

High-speed, SEO-first static site for the **R_LIT** game development Rust binary suite, built with **Astro + SolidJS**.

## Features

- **Astro SSG + SolidJS Islands**: Pre-rendered static HTML for all 25 routes with tiny SolidJS interactive islands (60fps Game Pipeline Viewport, one-line R2 installer, pipeline filter/search, and `--json` / `__schema` contract explorer).
- **Zero External Font / CDN Blocking**: System-native typography + inline SVG assets for instant FCP everywhere.
- **Full Bilingual SEO**: English default (`/`, `/tools/<slug>/`, `/contract/`) and Simplified Chinese (`/zh/`, `/zh/tools/<slug>/`, `/zh/contract/`) with `canonical`, `hreflang`, OpenGraph, JSON-LD (`SoftwareApplication`), `robots.txt`, `sitemap-index.xml`, and root `/llms.txt` + `/llms_cn.txt`.
- **Curated Game-Dev Scope**: Highlights the 10 game-production binaries (`mj_atlas`, `ui-trim`, `textexture`, `img_resize`, `maquette`, `audiogen`, `gamereel`, `mpreview`, `deskpet`, `looplog`) and the shared `crates/rlit_cli` contract.

## Commands

```bash
cd site
pnpm install
pnpm dev        # local dev server (http://localhost:4321)
pnpm check      # Astro + TypeScript strict check
pnpm build      # generates static output in site/dist/
pnpm preview    # preview production static build locally
```

Set `SITE_URL=https://your-domain.com` at build time to override the canonical & sitemap domain (defaults to `https://rlit.gamesci-lite.com`).
