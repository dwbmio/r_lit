import { createEffect, createSignal, onCleanup, onMount } from 'solid-js';
import type { Locale } from '@/data/i18n';

type Mode = 'atlas' | 'trim' | 'lowpoly' | 'sfx';
type SfxPreset = 'laser' | 'coin' | 'jump';

interface Props {
  locale: Locale;
}

const MODES: { id: Mode; label: string; tool: string }[] = [
  { id: 'atlas', label: 'Atlas', tool: 'mj_atlas' },
  { id: 'trim', label: 'UI Trim', tool: 'ui-trim' },
  { id: 'lowpoly', label: 'Low-Poly', tool: 'maquette' },
  { id: 'sfx', label: 'SFX', tool: 'audiogen' },
];

export default function GameStage(props: Props) {
  const [mode, setMode] = createSignal<Mode>('atlas');
  const [showMesh, setShowMesh] = createSignal(true);
  const [trimmed, setTrimmed] = createSignal(true);
  const [wireframe, setWireframe] = createSignal(false);
  const [activeSfx, setActiveSfx] = createSignal<SfxPreset>('coin');
  const [sfxPulse, setSfxPulse] = createSignal(0);

  let canvasRef: HTMLCanvasElement | undefined;
  let audioCtx: AudioContext | null = null;

  const playSynth = (preset: SfxPreset) => {
    setActiveSfx(preset);
    setSfxPulse(1);
    if (typeof window === 'undefined') return;
    try {
      const AC = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
      if (!AC) return;
      if (!audioCtx) audioCtx = new AC();
      if (audioCtx.state === 'suspended') {
        void audioCtx.resume();
      }
      const now = audioCtx.currentTime;
      const osc = audioCtx.createOscillator();
      const gain = audioCtx.createGain();
      osc.connect(gain);
      gain.connect(audioCtx.destination);

      if (preset === 'coin') {
        osc.type = 'square';
        osc.frequency.setValueAtTime(987.77, now);
        osc.frequency.setValueAtTime(1318.5, now + 0.065);
        gain.gain.setValueAtTime(0.08, now);
        gain.gain.exponentialRampToValueAtTime(0.0008, now + 0.28);
        osc.start(now);
        osc.stop(now + 0.29);
      } else if (preset === 'laser') {
        osc.type = 'sawtooth';
        osc.frequency.setValueAtTime(920, now);
        osc.frequency.exponentialRampToValueAtTime(140, now + 0.18);
        gain.gain.setValueAtTime(0.09, now);
        gain.gain.exponentialRampToValueAtTime(0.0008, now + 0.19);
        osc.start(now);
        osc.stop(now + 0.2);
      } else {
        osc.type = 'triangle';
        osc.frequency.setValueAtTime(220, now);
        osc.frequency.exponentialRampToValueAtTime(660, now + 0.16);
        gain.gain.setValueAtTime(0.11, now);
        gain.gain.exponentialRampToValueAtTime(0.0008, now + 0.22);
        osc.start(now);
        osc.stop(now + 0.23);
      }
    } catch {
      // Ignore blocked audio contexts cleanly
    }
  };

  onMount(() => {
    let raf = 0;
    let t = 0;
    let trimProgress = trimmed() ? 1 : 0;
    const reducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false;

    const renderFrame = () => {
      const canvas = canvasRef;
      if (!canvas) return;
      const ctx = canvas.getContext('2d');
      if (!ctx) return;

      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const rect = canvas.getBoundingClientRect();
      const w = Math.max(320, Math.round(rect.width));
      const h = Math.max(200, Math.round(rect.height));
      if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
        canvas.width = w * dpr;
        canvas.height = h * dpr;
      }

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);

      // Subtle viewport grid
      ctx.fillStyle = '#060912';
      ctx.fillRect(0, 0, w, h);
      ctx.strokeStyle = 'rgba(30, 44, 74, 0.45)';
      ctx.lineWidth = 1;
      for (let x = 24; x < w; x += 24) {
        ctx.beginPath();
        ctx.moveTo(x + 0.5, 0);
        ctx.lineTo(x + 0.5, h);
        ctx.stroke();
      }
      for (let y = 24; y < h; y += 24) {
        ctx.beginPath();
        ctx.moveTo(0, y + 0.5);
        ctx.lineTo(w, y + 0.5);
        ctx.stroke();
      }

      const cur = mode();
      if (cur === 'atlas') {
        drawAtlas(ctx, w, h, t, showMesh());
      } else if (cur === 'trim') {
        const target = trimmed() ? 1 : 0;
        trimProgress += (target - trimProgress) * (reducedMotion ? 1 : 0.14);
        drawTrim(ctx, w, h, trimProgress);
      } else if (cur === 'lowpoly') {
        drawLowPoly(ctx, w, h, t, wireframe());
      } else {
        const pulse = sfxPulse();
        if (pulse > 0.01) setSfxPulse(pulse * 0.92);
        drawSfx(ctx, w, h, t, activeSfx(), pulse);
      }

      if (!reducedMotion) {
        t += 0.022;
        raf = requestAnimationFrame(renderFrame);
      }
    };

    createEffect(() => {
      // Re-trigger draw on signal change when reduced motion is active
      mode();
      showMesh();
      trimmed();
      wireframe();
      activeSfx();
      if (reducedMotion) renderFrame();
    });

    raf = requestAnimationFrame(renderFrame);
    onCleanup(() => {
      cancelAnimationFrame(raf);
      if (audioCtx) {
        void audioCtx.close();
        audioCtx = null;
      }
    });
  });

  const metaLine = () => {
    const m = mode();
    if (m === 'atlas') {
      return showMesh()
        ? 'atlas_0.png · 94.2% fill · earcut mesh ON'
        : 'atlas_0.png · 94.2% fill · rect UV mode';
    }
    if (m === 'trim') {
      return trimmed()
        ? 'clean_icon.png · 184×212 · +6px pad · red guides stripped'
        : 'raw_icon.png · 512×512 · checkerboard + red crop lines';
    }
    if (m === 'lowpoly') {
      return wireframe()
        ? 'crystal_kit.maq · 64 tris · wireframe preview'
        : 'crystal_kit.maq · 64 tris · toon outline 2.5px -> .glb';
    }
    return `audiogen sfx · ${activeSfx()}.wav · 44.1kHz pure Rust`;
  };

  return (
    <div class="stage-card">
      <div class="stage-bar">
        <div class="stage-dots" aria-hidden="true">
          <span class="stage-dot" style={{ background: '#ff2e93' }} />
          <span class="stage-dot" style={{ background: '#ffb800' }} />
          <span class="stage-dot" style={{ background: '#2ef2a3' }} />
        </div>
        <span class="stage-title">
          {props.locale === 'zh' ? 'GAME PIPELINE VIEWPORT · 60FPS' : 'GAME PIPELINE VIEWPORT · 60FPS'}
        </span>
      </div>

      <div class="stage-tabs" role="tablist" aria-label="Pipeline viewport modes">
        {MODES.map((m) => (
          <button
            type="button"
            role="tab"
            aria-selected={mode() === m.id}
            class={`stage-tab ${mode() === m.id ? 'active' : ''}`}
            onClick={() => setMode(m.id)}
          >
            {m.label}
          </button>
        ))}
      </div>

      <div class="stage-canvas-wrap">
        <canvas ref={canvasRef} class="stage-canvas" aria-label="Interactive game pipeline canvas" />
      </div>

      <div class="stage-controls">
        <span class="stage-meta">{metaLine()}</span>
        <div class="stage-actions">
          {mode() === 'atlas' && (
            <button
              type="button"
              class={`stage-pill ${showMesh() ? 'active' : ''}`}
              onClick={() => setShowMesh((v) => !v)}
            >
              {showMesh()
                ? props.locale === 'zh' ? '多边形 Mesh: 开' : 'Polygon Mesh: ON'
                : props.locale === 'zh' ? '多边形 Mesh: 关' : 'Polygon Mesh: OFF'}
            </button>
          )}
          {mode() === 'trim' && (
            <button
              type="button"
              class={`stage-pill ${trimmed() ? 'active' : ''}`}
              onClick={() => setTrimmed((v) => !v)}
            >
              {trimmed()
                ? props.locale === 'zh' ? '查看原始脏图' : 'Show Raw Input'
                : props.locale === 'zh' ? '运行 ui-trim' : 'Run ui-trim'}
            </button>
          )}
          {mode() === 'lowpoly' && (
            <button
              type="button"
              class={`stage-pill ${wireframe() ? 'active' : ''}`}
              onClick={() => setWireframe((v) => !v)}
            >
              {wireframe()
                ? props.locale === 'zh' ? '切回实体描边' : 'Flat + Outline'
                : props.locale === 'zh' ? '线框模式' : 'Wireframe'}
            </button>
          )}
          {mode() === 'sfx' && (
            <>
              <button
                type="button"
                class={`stage-pill ${activeSfx() === 'coin' ? 'active' : ''}`}
                onClick={() => playSynth('coin')}
              >
                ▶ Coin
              </button>
              <button
                type="button"
                class={`stage-pill ${activeSfx() === 'laser' ? 'active' : ''}`}
                onClick={() => playSynth('laser')}
              >
                ▶ Laser
              </button>
              <button
                type="button"
                class={`stage-pill ${activeSfx() === 'jump' ? 'active' : ''}`}
                onClick={() => playSynth('jump')}
              >
                ▶ Jump
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function drawAtlas(ctx: CanvasRenderingContext2D, w: number, h: number, t: number, showMesh: boolean) {
  const pad = 18;
  const aw = w - pad * 2;
  const ah = h - pad * 2;

  ctx.strokeStyle = 'rgba(0, 229, 255, 0.35)';
  ctx.lineWidth = 1.5;
  ctx.strokeRect(pad, pad, aw, ah);

  const rects = [
    { x: 0.02, y: 0.04, rw: 0.44, rh: 0.54, name: 'hero_idle.png', color: '#00e5ff', shape: 'gem' },
    { x: 0.48, y: 0.04, rw: 0.25, rh: 0.42, name: 'potion.png', color: '#ff2e93', shape: 'potion' },
    { x: 0.75, y: 0.04, rw: 0.23, rh: 0.54, name: 'blade.png', color: '#ffb800', shape: 'sword' },
    { x: 0.02, y: 0.62, rw: 0.31, rh: 0.34, name: 'slime_0.png', color: '#2ef2a3', shape: 'slime' },
    { x: 0.35, y: 0.62, rw: 0.38, rh: 0.34, name: 'shield.png', color: '#7aa7ff', shape: 'shield' },
    { x: 0.48, y: 0.49, rw: 0.25, rh: 0.1, name: 'hp_bar.png', color: '#ff2e93', shape: 'bar' },
    { x: 0.75, y: 0.62, rw: 0.23, rh: 0.34, name: 'coin_x4.png', color: '#ffb800', shape: 'coin' },
  ];

  const activeIdx = Math.floor(t * 0.7) % rects.length;

  rects.forEach((r, idx) => {
    const rx = pad + r.x * aw;
    const ry = pad + r.y * ah;
    const rw = r.rw * aw;
    const rh = r.rh * ah;
    const isHot = idx === activeIdx;

    ctx.fillStyle = isHot ? 'rgba(0, 229, 255, 0.12)' : 'rgba(16, 24, 42, 0.88)';
    ctx.fillRect(rx, ry, rw, rh);
    ctx.strokeStyle = isHot ? r.color : 'rgba(46, 64, 102, 0.9)';
    ctx.lineWidth = isHot ? 2 : 1;
    ctx.strokeRect(rx, ry, rw, rh);

    const cx = rx + rw / 2;
    const cy = ry + rh / 2;
    const s = Math.min(rw, rh) * 0.32;

    // Draw crisp vector game sprite silhouette
    ctx.fillStyle = r.color;
    ctx.globalAlpha = 0.26;
    ctx.beginPath();
    if (r.shape === 'gem') {
      ctx.moveTo(cx, cy - s);
      ctx.lineTo(cx + s * 0.85, cy - s * 0.15);
      ctx.lineTo(cx + s * 0.55, cy + s);
      ctx.lineTo(cx - s * 0.55, cy + s);
      ctx.lineTo(cx - s * 0.85, cy - s * 0.15);
    } else if (r.shape === 'sword') {
      ctx.moveTo(cx, cy - s * 1.1);
      ctx.lineTo(cx + s * 0.28, cy + s * 0.35);
      ctx.lineTo(cx + s * 0.65, cy + s * 0.35);
      ctx.lineTo(cx + s * 0.18, cy + s * 0.62);
      ctx.lineTo(cx + s * 0.18, cy + s);
      ctx.lineTo(cx - s * 0.18, cy + s);
      ctx.lineTo(cx - s * 0.18, cy + s * 0.62);
      ctx.lineTo(cx - s * 0.65, cy + s * 0.35);
      ctx.lineTo(cx - s * 0.28, cy + s * 0.35);
    } else if (r.shape === 'slime') {
      ctx.arc(cx, cy + s * 0.15, s * 0.85, Math.PI, 0);
      ctx.lineTo(cx + s * 0.85, cy + s * 0.65);
      ctx.lineTo(cx - s * 0.85, cy + s * 0.65);
    } else if (r.shape === 'bar') {
      ctx.rect(rx + 8, cy - 4, rw - 16, 8);
    } else {
      ctx.arc(cx, cy, s * 0.8, 0, Math.PI * 2);
    }
    ctx.closePath();
    ctx.fill();
    ctx.globalAlpha = 1;

    ctx.strokeStyle = r.color;
    ctx.lineWidth = 1.6;
    ctx.stroke();

    // Optional Earcut triangulation wireframe
    if (showMesh && r.shape !== 'bar') {
      ctx.strokeStyle = 'rgba(238, 243, 255, 0.42)';
      ctx.lineWidth = 0.85;
      ctx.beginPath();
      ctx.moveTo(cx, cy - s * 0.85);
      ctx.lineTo(cx + s * 0.65, cy + s * 0.55);
      ctx.lineTo(cx - s * 0.65, cy + s * 0.55);
      ctx.closePath();
      ctx.moveTo(cx, cy - s * 0.85);
      ctx.lineTo(cx, cy + s * 0.55);
      ctx.stroke();
    }

    ctx.fillStyle = isHot ? '#eef3ff' : '#8598be';
    ctx.font = '600 10px ui-monospace, SFMono-Regular, Menlo, monospace';
    ctx.fillText(r.name, rx + 6, ry + 13);
  });
}

function drawTrim(ctx: CanvasRenderingContext2D, w: number, h: number, progress: number) {
  const cx = w / 2;
  const cy = h / 2;
  const rawSize = Math.min(w * 0.72, h * 0.78);
  const tightW = rawSize * 0.54;
  const tightH = rawSize * 0.62;

  const boxW = rawSize + (tightW - rawSize) * progress;
  const boxH = rawSize + (tightH - rawSize) * progress;
  const bx = cx - boxW / 2;
  const by = cy - boxH / 2;

  // Fake checkerboard background fading out as ui-trim cleans it
  const dirtyAlpha = 1 - progress;
  if (dirtyAlpha > 0.02) {
    ctx.save();
    ctx.globalAlpha = dirtyAlpha;
    const cell = 12;
    const rx = cx - rawSize / 2;
    const ry = cy - rawSize / 2;
    for (let y = 0; y < rawSize; y += cell) {
      for (let x = 0; x < rawSize; x += cell) {
        const even = ((x / cell) + (y / cell)) % 2 === 0;
        ctx.fillStyle = even ? '#2d3345' : '#1d2230';
        ctx.fillRect(rx + x, ry + y, Math.min(cell, rawSize - x), Math.min(cell, rawSize - y));
      }
    }
    // Red crop guide lines that ui-trim removes
    ctx.strokeStyle = '#ff385c';
    ctx.lineWidth = 2;
    ctx.strokeRect(rx + 6, ry + 6, rawSize - 12, rawSize - 12);
    ctx.beginPath();
    ctx.moveTo(rx, ry + rawSize * 0.14);
    ctx.lineTo(rx + rawSize, ry + rawSize * 0.14);
    ctx.stroke();
    ctx.restore();
  }

  // Transparent subtle grid inside clean bbox
  ctx.fillStyle = 'rgba(0, 229, 255, 0.05)';
  ctx.fillRect(bx, by, boxW, boxH);

  // RPG Shield Gem UI icon
  const s = Math.min(tightW, tightH) * 0.38;
  ctx.beginPath();
  ctx.moveTo(cx, cy - s * 1.05);
  ctx.lineTo(cx + s * 0.9, cy - s * 0.45);
  ctx.lineTo(cx + s * 0.72, cy + s * 0.58);
  ctx.lineTo(cx, cy + s * 1.08);
  ctx.lineTo(cx - s * 0.72, cy + s * 0.58);
  ctx.lineTo(cx - s * 0.9, cy - s * 0.45);
  ctx.closePath();
  const grad = ctx.createLinearGradient(cx - s, cy - s, cx + s, cy + s);
  grad.addColorStop(0, '#00e5ff');
  grad.addColorStop(0.55, '#5974ff');
  grad.addColorStop(1, '#ff2e93');
  ctx.fillStyle = grad;
  ctx.fill();
  ctx.strokeStyle = '#eef3ff';
  ctx.lineWidth = 2.5;
  ctx.stroke();

  // Inner facet shine
  ctx.beginPath();
  ctx.moveTo(cx, cy - s * 0.65);
  ctx.lineTo(cx + s * 0.44, cy - s * 0.2);
  ctx.lineTo(cx, cy + s * 0.52);
  ctx.lineTo(cx - s * 0.44, cy - s * 0.2);
  ctx.closePath();
  ctx.fillStyle = 'rgba(255, 255, 255, 0.22)';
  ctx.fill();

  // Tight bbox overlay
  ctx.strokeStyle = progress > 0.5 ? '#2ef2a3' : '#ffb800';
  ctx.lineWidth = 1.6;
  ctx.setLineDash([5, 4]);
  ctx.strokeRect(bx, by, boxW, boxH);
  ctx.setLineDash([]);

  ctx.fillStyle = progress > 0.5 ? '#2ef2a3' : '#ff7b93';
  ctx.font = '700 11px ui-monospace, SFMono-Regular, Menlo, monospace';
  ctx.fillText(
    progress > 0.5 ? 'TRIM BBOX · RGBA8 · +6px PAD' : 'RAW AI PNG · RED CROP GUIDES',
    16,
    24
  );
}

function drawLowPoly(ctx: CanvasRenderingContext2D, w: number, h: number, t: number, wireframe: boolean) {
  const cx = w / 2;
  const cy = h / 2;
  const scale = Math.min(w, h) * 0.34;

  // Octahedral game crystal vertices
  const verts: [number, number, number][] = [
    [0, -1.25, 0],
    [0.85, -0.1, 0],
    [0, -0.1, 0.85],
    [-0.85, -0.1, 0],
    [0, -0.1, -0.85],
    [0, 1.15, 0],
  ];

  const faces: [number, number, number, string][] = [
    [0, 1, 2, '#00e5ff'],
    [0, 2, 3, '#3c8dff'],
    [0, 3, 4, '#a14dff'],
    [0, 4, 1, '#ff2e93'],
    [5, 2, 1, '#00a6c7'],
    [5, 3, 2, '#2963cc'],
    [5, 4, 3, '#7230c4'],
    [5, 1, 4, '#c71e72'],
  ];

  const rotY = t * 0.9;
  const rotX = 0.32 + Math.sin(t * 0.6) * 0.12;
  const cosY = Math.cos(rotY);
  const sinY = Math.sin(rotY);
  const cosX = Math.cos(rotX);
  const sinX = Math.sin(rotX);

  const projected = verts.map(([x, y, z]) => {
    const x1 = x * cosY - z * sinY;
    const z1 = x * sinY + z * cosY;
    const y2 = y * cosX - z1 * sinX;
    const z2 = y * sinX + z1 * cosX;
    const perspective = 3.2 / (3.2 + z2);
    return {
      x: cx + x1 * scale * perspective,
      y: cy + y2 * scale * perspective,
      z: z2,
    };
  });

  // Ground grid ring
  ctx.strokeStyle = 'rgba(0, 229, 255, 0.25)';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.ellipse(cx, cy + scale * 0.95, scale * 1.05, scale * 0.28, 0, 0, Math.PI * 2);
  ctx.stroke();

  // Sort faces back-to-front
  const sorted = faces
    .map(([a, b, c, color]) => ({
      a,
      b,
      c,
      color,
      z: (projected[a].z + projected[b].z + projected[c].z) / 3,
    }))
    .sort((f1, f2) => f2.z - f1.z);

  sorted.forEach(({ a, b, c, color }) => {
    const pa = projected[a];
    const pb = projected[b];
    const pc = projected[c];
    ctx.beginPath();
    ctx.moveTo(pa.x, pa.y);
    ctx.lineTo(pb.x, pb.y);
    ctx.lineTo(pc.x, pc.y);
    ctx.closePath();

    if (!wireframe) {
      ctx.fillStyle = color;
      ctx.globalAlpha = 0.78;
      ctx.fill();
      ctx.globalAlpha = 1;
      ctx.strokeStyle = '#07090f';
      ctx.lineWidth = 2.2;
      ctx.stroke();
    } else {
      ctx.strokeStyle = '#00e5ff';
      ctx.lineWidth = 1.5;
      ctx.stroke();
    }
  });

  ctx.fillStyle = '#c8d6f5';
  ctx.font = '700 11px ui-monospace, SFMono-Regular, Menlo, monospace';
  ctx.fillText('MAQUETTE · BEVY 0.18 · GLTF/GLB EXPORT', 16, 24);
}

function drawSfx(
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  t: number,
  preset: SfxPreset,
  pulse: number
) {
  const cy = h / 2;
  const amp = h * (0.24 + pulse * 0.14);

  // Center line
  ctx.strokeStyle = 'rgba(138, 158, 198, 0.25)';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(16, cy);
  ctx.lineTo(w - 16, cy);
  ctx.stroke();

  const color = preset === 'coin' ? '#ffb800' : preset === 'laser' ? '#ff2e93' : '#2ef2a3';

  // Glow stroke
  ctx.strokeStyle = color;
  ctx.lineWidth = 2.4;
  ctx.beginPath();
  const samples = 140;
  for (let i = 0; i <= samples; i++) {
    const u = i / samples;
    const x = 16 + u * (w - 32);
    const env = Math.sin(u * Math.PI) * Math.exp(-u * 1.4);
    let wave = 0;
    if (preset === 'coin') {
      const freq = u < 0.35 ? 24 : 38;
      wave = Math.sign(Math.sin(u * freq + t * 5));
    } else if (preset === 'laser') {
      const freq = 52 * (1 - u * 0.72);
      wave = ((u * freq + t * 4) % 1) * 2 - 1;
    } else {
      const freq = 14 + u * 26;
      wave = Math.sin(u * freq + t * 4.5);
    }
    const y = cy + wave * env * amp;
    if (i === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  }
  ctx.stroke();

  // Envelope bar ticks
  ctx.fillStyle = color;
  ctx.globalAlpha = 0.22;
  for (let i = 0; i < 24; i++) {
    const u = i / 24;
    const bx = 20 + u * (w - 40);
    const bh = Math.max(4, Math.abs(Math.sin(u * 9 + t * 3)) * Math.exp(-u * 1.2) * (h * 0.32));
    ctx.fillRect(bx, h - 18 - bh * 0.45, 5, bh * 0.45);
  }
  ctx.globalAlpha = 1;

  ctx.fillStyle = color;
  ctx.font = '700 11px ui-monospace, SFMono-Regular, Menlo, monospace';
  ctx.fillText(`AUDIOGEN · PROCEDURAL ${preset.toUpperCase()} · CLICK TO AUDITION`, 16, 24);
}
