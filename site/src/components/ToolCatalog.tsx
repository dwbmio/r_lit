import { For, Show, createEffect, createMemo, createSignal, onCleanup, onMount } from 'solid-js';
import { UI, localePath, pick, type Locale } from '@/data/i18n';
import {
  CATEGORY_META,
  HFROG_BASE,
  REPO_URL,
  type InstallKind,
  type PipelineCategory,
} from '@/data/tools';
import {
  buildFallbackLlmsUrl,
  buildFallbackReadmeUrl,
  buildInstallCmd,
  cleanVersionString,
  fetchHfrogSoftwares,
  inferCategoryFromHfrog,
  isRlitHfrogSoftware,
  pickLatestHfrogVersion,
  type HfrogPlatformAsset,
  type HfrogSoftwareRecord,
} from '@/data/hfrog';

export interface ToolCardItem {
  slug: string;
  dir: string;
  name: string;
  version: string;
  category: PipelineCategory;
  accent: 'cyan' | 'magenta' | 'gold' | 'emerald';
  installKind: InstallKind;
  installCmd: string;
  contractV1: boolean;
  engines: string[];
  metric: string;
  tagline: string;
  searchHaystack: string;
  hasStaticPage?: boolean;
  hfrogId?: number;
  hfrogTags?: string[];
  hfrogCategoryName?: string;
  hfrogReadmeUrl?: string;
  hfrogLlmsUrl?: string;
  hfrogLatestNotes?: string;
  hfrogPlatforms?: HfrogPlatformAsset[];
  hfrogVersionCount?: number;
  fromHfrogOnly?: boolean;
}

interface Props {
  locale: Locale;
  items: ToolCardItem[];
}

const CATEGORIES: PipelineCategory[] = ['2d', '3d', 'av', 'debug', 'ops'];

const REGISTER_SNIPPET = `curl -sS -X POST ${HFROG_BASE} \\
  -H 'Content-Type: application/json' \\
  -d '{
    "name": "my-new-tool",
    "description": "One-line description of what this CLI does",
    "install_command": "curl -fsSL https://r2.gamesci-lite.com/r_lit/my-new-tool/install.sh | bash",
    "install_script_url": "https://r2.gamesci-lite.com/r_lit/my-new-tool/install.sh",
    "category": "cli",
    "tags": ["rlit", "tool:devtools"]
  }'`;

function formatBytes(n?: number): string {
  if (!n || n <= 0) return '—';
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(2)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${n} B`;
}

export default function ToolCatalog(props: Props) {
  const [activeCat, setActiveCat] = createSignal<'all' | PipelineCategory>('all');
  const [query, setQuery] = createSignal('');
  const [copiedSlug, setCopiedSlug] = createSignal<string | null>(null);
  const [scope, setScope] = createSignal<'rlit' | 'all_hfrog'>('rlit');
  const [syncState, setSyncState] = createSignal<'idle' | 'loading' | 'synced' | 'offline'>('idle');
  const [hfrogRecords, setHfrogRecords] = createSignal<HfrogSoftwareRecord[]>([]);
  const [syncedAt, setSyncedAt] = createSignal<string>('');
  const [drawerTool, setDrawerTool] = createSignal<ToolCardItem | null>(null);
  const [showRegHelp, setShowRegHelp] = createSignal(false);

  const loadFromHfrog = async () => {
    setSyncState('loading');
    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), 9000);
    try {
      const list = await fetchHfrogSoftwares(controller.signal);
      setHfrogRecords(list);
      setSyncState('synced');
      const now = new Date();
      setSyncedAt(now.toTimeString().slice(0, 8));
    } catch {
      setSyncState('offline');
    } finally {
      window.clearTimeout(timer);
    }
  };

  onMount(() => {
    void loadFromHfrog();
  });

  createEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setDrawerTool(null);
        setShowRegHelp(false);
      }
    };
    window.addEventListener('keydown', onKey);
    onCleanup(() => window.removeEventListener('keydown', onKey));
  });

  const mergedItems = createMemo<ToolCardItem[]>(() => {
    const staticMap = new Map<string, ToolCardItem>();
    const orderedBase: ToolCardItem[] = [];
    for (const item of props.items) {
      const copy: ToolCardItem = { ...item, hasStaticPage: true };
      staticMap.set(item.slug.toLowerCase(), copy);
      staticMap.set(item.name.toLowerCase(), copy);
      orderedBase.push(copy);
    }

    const records = hfrogRecords();
    if (!records.length) return orderedBase;

    const picked = scope() === 'all_hfrog' ? records : records.filter(isRlitHfrogSoftware);
    const outMap = new Map<string, ToolCardItem>();

    // First keep curated static items (for r_lit scope), enriched by HFrog live metadata
    if (scope() === 'rlit') {
      for (const base of orderedBase) {
        outMap.set(base.name.toLowerCase(), { ...base });
      }
    }

    for (const sw of picked) {
      const key = sw.name.toLowerCase();
      const latest = pickLatestHfrogVersion(sw);
      const platforms = latest?.platforms || [];
      const versionStr = cleanVersionString(latest?.version);
      const tags = Array.isArray(sw.tags) ? sw.tags : [];
      const readmeUrl = buildFallbackReadmeUrl(sw);
      const llmsUrl = buildFallbackLlmsUrl(sw, props.locale);
      const installCmd = buildInstallCmd(sw);
      const existing = outMap.get(key) || staticMap.get(key);

      if (existing) {
        outMap.set(key, {
          ...existing,
          version: latest ? versionStr : existing.version,
          installKind: sw.install_script_url ? 'r2' : existing.installKind,
          installCmd: sw.install_command || existing.installCmd,
          hfrogId: sw.id,
          hfrogTags: tags,
          hfrogCategoryName: sw.category_name || sw.category || undefined,
          hfrogReadmeUrl: readmeUrl,
          hfrogLlmsUrl: llmsUrl,
          hfrogLatestNotes: latest?.release_notes || undefined,
          hfrogPlatforms: platforms,
          hfrogVersionCount: (sw.versions || []).length,
          searchHaystack: `${existing.searchHaystack} ${tags.join(' ')} hfrog #${sw.id}`.toLowerCase(),
        });
      } else {
        const { category, accent } = inferCategoryFromHfrog(sw);
        const platNames = platforms
          .map((p) => p.platform_display_name || p.platform_code)
          .filter(Boolean);
        const isCli = (sw.category || '').toLowerCase() === 'cli' || tags.includes('tool:devtools');
        const tagline =
          (sw.description || '').trim() ||
          (props.locale === 'zh'
            ? `HFrog 注册制品 #${sw.id}（${sw.category_name || sw.category || 'tool'}）`
            : `Registered in HFrog #${sw.id} (${sw.category_name || sw.category || 'tool'})`);
        outMap.set(key, {
          slug: sw.name,
          dir: sw.name,
          name: sw.name,
          version: versionStr,
          category,
          accent,
          installKind: sw.install_script_url ? 'r2' : 'source',
          installCmd,
          contractV1: isCli && isRlitHfrogSoftware(sw),
          engines: platNames.length ? platNames.slice(0, 3) : tags.length ? tags : ['HFrog Registry'],
          metric:
            platforms.length > 0
              ? props.locale === 'zh'
                ? `🐸 HFrog 实时 · ${platforms.length} 平台产物`
                : `🐸 HFrog Live · ${platforms.length} targets`
              : props.locale === 'zh'
                ? `🐸 HFrog 注册表 #${sw.id}`
                : `🐸 HFrog Registry #${sw.id}`,
          tagline,
          searchHaystack: [
            sw.name,
            tagline,
            tags.join(' '),
            sw.category || '',
            sw.category_name || '',
            platNames.join(' '),
            `hfrog #${sw.id}`,
          ]
            .join(' ')
            .toLowerCase(),
          hasStaticPage: false,
          fromHfrogOnly: true,
          hfrogId: sw.id,
          hfrogTags: tags,
          hfrogCategoryName: sw.category_name || sw.category || undefined,
          hfrogReadmeUrl: readmeUrl,
          hfrogLlmsUrl: llmsUrl,
          hfrogLatestNotes: latest?.release_notes || undefined,
          hfrogPlatforms: platforms,
          hfrogVersionCount: (sw.versions || []).length,
        });
      }
    }

    return Array.from(outMap.values());
  });

  const dynamicCount = createMemo(() => mergedItems().filter((t) => t.fromHfrogOnly).length);
  const hfrogSyncedCount = createMemo(() => mergedItems().filter((t) => Boolean(t.hfrogId)).length);

  const filtered = createMemo(() => {
    const cat = activeCat();
    const q = query().trim().toLowerCase();
    return mergedItems().filter((tool) => {
      if (cat !== 'all' && tool.category !== cat) return false;
      if (!q) return true;
      return tool.searchHaystack.includes(q);
    });
  });

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedSlug(key);
      window.setTimeout(() => {
        if (copiedSlug() === key) setCopiedSlug(null);
      }, 1600);
    } catch {
      // Ignore clipboard failures
    }
  };

  const installBadgeLabel = (tool: ToolCardItem) => {
    if (tool.installKind === 'r2') return pick(UI.catalog.installR2, props.locale);
    if (tool.installKind === 'godot') return pick(UI.catalog.installGodot, props.locale);
    return pick(UI.catalog.installSource, props.locale);
  };

  return (
    <div>
      {/* HFrog Registry Live Sync Strip */}
      <div class="hfrog-reg-bar">
        <div class="hfrog-reg-status">
          <span class={`hfrog-dot ${syncState()}`} aria-hidden="true"></span>
          <Show
            when={syncState() === 'synced'}
            fallback={
              <span>
                {syncState() === 'loading'
                  ? props.locale === 'zh'
                    ? '🐸 正在从 HFrog 注册表实时拉取工具列表...'
                    : '🐸 Syncing live tool catalog from HFrog registry...'
                  : props.locale === 'zh'
                    ? '📦 当前显示静态快照（HFrog 暂不可达）'
                    : '📦 Showing static fallback snapshot (HFrog unreachable)'}
              </span>
            }
          >
            <span>
              {props.locale === 'zh'
                ? `🐸 HFrog 注册制实时同步 · 共 ${mergedItems().length} 款（已关联 HFrog ${hfrogSyncedCount()} 款，动态新发现 ${dynamicCount()} 款）· ${syncedAt()}`
                : `🐸 HFrog Live Registry · ${mergedItems().length} tools (${hfrogSyncedCount()} synced, ${dynamicCount()} dynamic) · ${syncedAt()}`}
            </span>
          </Show>
        </div>

        <div class="hfrog-reg-actions">
          <div class="hfrog-scope-toggle" role="group" aria-label="Registry scope">
            <button
              type="button"
              class={`hfrog-mini-btn ${scope() === 'rlit' ? 'active' : ''}`}
              onClick={() => setScope('rlit')}
            >
              {props.locale === 'zh' ? 'r_lit 工具集' : 'r_lit Suite'}
            </button>
            <button
              type="button"
              class={`hfrog-mini-btn ${scope() === 'all_hfrog' ? 'active' : ''}`}
              onClick={() => setScope('all_hfrog')}
            >
              {props.locale === 'zh'
                ? `HFrog 全库 (${hfrogRecords().length || '…'})`
                : `All HFrog (${hfrogRecords().length || '…'})`}
            </button>
          </div>
          <button
            type="button"
            class="hfrog-mini-btn"
            onClick={() => void loadFromHfrog()}
            disabled={syncState() === 'loading'}
          >
            {props.locale === 'zh' ? '↻ 刷新' : '↻ Refresh'}
          </button>
          <button
            type="button"
            class={`hfrog-mini-btn ${showRegHelp() ? 'active' : ''}`}
            onClick={() => setShowRegHelp((v) => !v)}
          >
            {props.locale === 'zh' ? '＋ 注册新工具' : '＋ Register Tool'}
          </button>
        </div>
      </div>

      <Show when={showRegHelp()}>
        <div class="hfrog-reg-help">
          <div class="hfrog-reg-help-head">
            <strong>
              {props.locale === 'zh'
                ? '免改静态官网：向 HFrog 注册软件（带 "rlit" 标签）即自动上架本目录'
                : 'Zero-edit registry: POST to HFrog with tag "rlit" to auto-publish here'}
            </strong>
            <button
              type="button"
              class={`copy-btn ${copiedSlug() === '__reg__' ? 'copied' : ''}`}
              onClick={() => copyText('__reg__', REGISTER_SNIPPET)}
            >
              {copiedSlug() === '__reg__'
                ? pick(UI.quickInstall.copied, props.locale)
                : pick(UI.quickInstall.copy, props.locale)}
            </button>
          </div>
          <pre class="code-block"><code>{REGISTER_SNIPPET}</code></pre>
        </div>
      </Show>

      <div class="catalog-bar">
        <div class="filter-tabs" role="tablist" aria-label="Game pipeline category filter">
          <button
            type="button"
            role="tab"
            aria-selected={activeCat() === 'all'}
            class={`filter-tab ${activeCat() === 'all' ? 'active' : ''}`}
            onClick={() => setActiveCat('all')}
          >
            {pick(UI.catalog.all, props.locale)} ({mergedItems().length})
          </button>
          <For each={CATEGORIES}>
            {(cat) => {
              const count = () => mergedItems().filter((t) => t.category === cat).length;
              return (
                <Show when={count() > 0}>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={activeCat() === cat}
                    class={`filter-tab ${activeCat() === cat ? 'active' : ''}`}
                    onClick={() => setActiveCat(cat)}
                  >
                    {pick(CATEGORY_META[cat].label, props.locale)} ({count()})
                  </button>
                </Show>
              );
            }}
          </For>
        </div>

        <input
          type="search"
          class="search-input"
          value={query()}
          onInput={(e) => setQuery(e.currentTarget.value)}
          placeholder={pick(UI.catalog.searchPlaceholder, props.locale)}
          aria-label={pick(UI.catalog.searchPlaceholder, props.locale)}
        />
      </div>

      <Show
        when={filtered().length > 0}
        fallback={<p style={{ color: 'var(--text-dim)', padding: '24px 0' }}>{pick(UI.catalog.empty, props.locale)}</p>}
      >
        <div class="tools-grid">
          <For each={filtered()}>
            {(tool) => (
              <article class="tool-card" data-accent={tool.accent}>
                <div class="tool-head">
                  <div class="tool-title-row">
                    <Show
                      when={tool.hasStaticPage}
                      fallback={
                        <button
                          type="button"
                          class="tool-name tool-name-btn"
                          onClick={() => setDrawerTool(tool)}
                        >
                          {tool.name}
                        </button>
                      }
                    >
                      <a class="tool-name" href={localePath(`/tools/${tool.slug}/`, props.locale)}>
                        {tool.name}
                      </a>
                    </Show>
                    <span class="tool-ver">v{tool.version}</span>
                  </div>
                  <span class={`badge badge-${tool.accent}`}>
                    {pick(CATEGORY_META[tool.category].label, props.locale)}
                  </span>
                </div>

                <p class="tool-tagline">{tool.tagline}</p>

                <div class="tool-meta-row">
                  <span class={`badge badge-${tool.accent}`}>{tool.metric}</span>
                  <span class="badge badge-muted">{installBadgeLabel(tool)}</span>
                  <Show when={tool.hfrogId}>
                    <span class="badge badge-emerald">🐸 HFrog #{tool.hfrogId}</span>
                  </Show>
                  <Show when={tool.contractV1}>
                    <span class="badge badge-cyan">--json · __schema</span>
                  </Show>
                </div>

                <div class="tool-cmd">
                  <span class="qi-prompt" aria-hidden="true">$</span>
                  <code>{tool.installCmd}</code>
                  <button
                    type="button"
                    class={`copy-btn ${copiedSlug() === tool.slug ? 'copied' : ''}`}
                    onClick={() => copyText(tool.slug, tool.installCmd)}
                  >
                    {copiedSlug() === tool.slug
                      ? pick(UI.quickInstall.copied, props.locale)
                      : pick(UI.quickInstall.copy, props.locale)}
                  </button>
                </div>

                <div class="tool-foot">
                  <div class="tool-links">
                    <Show
                      when={tool.hasStaticPage}
                      fallback={
                        <button
                          type="button"
                          class="text-link text-link-btn"
                          onClick={() => setDrawerTool(tool)}
                        >
                          {props.locale === 'zh' ? '🐸 注册详情 / 产物 →' : '🐸 Registry Details →'}
                        </button>
                      }
                    >
                      <a class="text-link" href={localePath(`/tools/${tool.slug}/`, props.locale)}>
                        {pick(UI.catalog.details, props.locale)} →
                      </a>
                      <Show when={tool.hfrogId}>
                        <button
                          type="button"
                          class="text-link-dim text-link-btn"
                          onClick={() => setDrawerTool(tool)}
                        >
                          {props.locale === 'zh' ? '🐸 制品' : '🐸 Releases'}
                        </button>
                      </Show>
                    </Show>
                    <a
                      class="text-link-dim"
                      href={tool.hfrogReadmeUrl || `${REPO_URL}/tree/main/${tool.dir}`}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      {tool.fromHfrogOnly ? 'README' : 'GitHub'}
                    </a>
                    <a
                      class="text-link-dim"
                      href={
                        tool.hfrogLlmsUrl ||
                        `${REPO_URL}/blob/main/${tool.dir}/${props.locale === 'zh' ? 'llms_cn.txt' : 'llms.txt'}`
                      }
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      llms.txt
                    </a>
                  </div>
                  <span class="tool-ver">{tool.engines.slice(0, 2).join(' · ')}</span>
                </div>
              </article>
            )}
          </For>
        </div>
      </Show>

      {/* Dynamic HFrog Registry Detail / Try-It Drawer (no static page edit required!) */}
      <Show when={drawerTool()}>
        {(active) => (
          <div class="hfrog-modal-backdrop" onClick={() => setDrawerTool(null)}>
            <div class="hfrog-modal" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
              <div class="hfrog-modal-head">
                <div>
                  <div class="tool-title-row">
                    <h3 class="hfrog-modal-title">{active().name}</h3>
                    <span class="tool-ver">v{active().version}</span>
                    <Show when={active().hfrogId}>
                      <span class="badge badge-emerald">🐸 HFrog #{active().hfrogId}</span>
                    </Show>
                  </div>
                  <Show when={active().hfrogTags?.length}>
                    <div class="tool-meta-row" style={{ 'margin-top': '6px' }}>
                      <For each={active().hfrogTags || []}>
                        {(tg) => <span class="badge badge-muted">#{tg}</span>}
                      </For>
                    </div>
                  </Show>
                </div>
                <button
                  type="button"
                  class="hfrog-mini-btn"
                  onClick={() => setDrawerTool(null)}
                  aria-label="Close"
                >
                  ✕
                </button>
              </div>

              <p class="hfrog-modal-desc">{active().tagline}</p>

              <div class="hfrog-modal-sec">
                <div class="hfrog-modal-label">
                  {props.locale === 'zh' ? '一键安装 / Try It 命令' : 'Install / Try It Command'}
                </div>
                <div class="tool-cmd">
                  <span class="qi-prompt" aria-hidden="true">$</span>
                  <code>{active().installCmd}</code>
                  <button
                    type="button"
                    class={`copy-btn ${copiedSlug() === '__modal__' ? 'copied' : ''}`}
                    onClick={() => copyText('__modal__', active().installCmd)}
                  >
                    {copiedSlug() === '__modal__'
                      ? pick(UI.quickInstall.copied, props.locale)
                      : pick(UI.quickInstall.copy, props.locale)}
                  </button>
                </div>
              </div>

              <Show when={active().hfrogLatestNotes}>
                <div class="hfrog-modal-sec">
                  <div class="hfrog-modal-label">
                    {props.locale === 'zh' ? '最新版本说明' : 'Latest Release Notes'}
                  </div>
                  <div class="hfrog-notes">{active().hfrogLatestNotes}</div>
                </div>
              </Show>

              <div class="hfrog-modal-sec">
                <div class="hfrog-modal-label">
                  {props.locale === 'zh'
                    ? `HFrog 托管制品列表（共 ${active().hfrogVersionCount || 0} 个历史版本）`
                    : `HFrog Hosted Binaries (${active().hfrogVersionCount || 0} versions)`}
                </div>
                <Show
                  when={(active().hfrogPlatforms || []).length > 0}
                  fallback={
                    <p class="hfrog-empty-hint">
                      {props.locale === 'zh'
                        ? '已登记软件元数据，待 Jenkins 交叉编译触发首个版本后自动展示多平台二进制下载链接。'
                        : 'Software metadata registered in HFrog. Platform binary downloads will appear automatically after the first CI release.'}
                    </p>
                  }
                >
                  <div class="hfrog-plat-list">
                    <For each={active().hfrogPlatforms || []}>
                      {(p) => (
                        <div class="hfrog-plat-row">
                          <div>
                            <div class="hfrog-plat-name">
                              {p.platform_display_name || p.platform_code}
                            </div>
                            <div class="hfrog-plat-meta">
                              {p.platform_code} · {formatBytes(p.file_size)}
                              {p.checksum_sha256 ? ` · sha256:${p.checksum_sha256.slice(0, 12)}` : ''}
                            </div>
                          </div>
                          <Show when={p.download_url}>
                            <a
                              class="hfrog-mini-btn"
                              href={p.download_url}
                              target="_blank"
                              rel="noopener noreferrer"
                            >
                              {props.locale === 'zh' ? '下载 ↓' : 'Download ↓'}
                            </a>
                          </Show>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>

              <div class="hfrog-modal-foot">
                <a
                  class="text-link"
                  href={active().hfrogReadmeUrl || `${REPO_URL}/tree/main/${active().dir}`}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  README ↗
                </a>
                <a
                  class="text-link"
                  href={active().hfrogLlmsUrl || `${REPO_URL}/blob/main/${active().dir}/llms.txt`}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  llms.txt ↗
                </a>
                <a
                  class="text-link-dim"
                  href={`${HFROG_BASE}/${encodeURIComponent(active().name)}`}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  HFrog JSON API ↗
                </a>
              </div>
            </div>
          </div>
        )}
      </Show>
    </div>
  );
}
