import { HFROG_BASE, R2_BASE, REPO_URL, type PipelineCategory } from './tools';

export interface HfrogPlatformAsset {
  platform_code: string;
  platform_display_name?: string;
  download_url?: string;
  file_size?: number;
  checksum_sha256?: string;
}

export interface HfrogVersionEntry {
  id: number;
  version: string;
  is_latest?: boolean;
  release_notes?: string;
  created_at?: string;
  created_by?: string;
  git_commit?: string;
  platforms?: HfrogPlatformAsset[];
}

export interface HfrogSoftwareRecord {
  id: number;
  name: string;
  appid?: string | null;
  runtime?: string | null;
  description?: string | null;
  install_script_url?: string | null;
  install_command?: string | null;
  source_type?: string | null;
  category?: string | null;
  category_name?: string | null;
  tags?: string[] | null;
  llms_txt?: string | null;
  readme_url?: string | null;
  versions?: HfrogVersionEntry[] | null;
}

export function isRlitHfrogSoftware(sw: HfrogSoftwareRecord): boolean {
  const tags = Array.isArray(sw.tags) ? sw.tags : [];
  if (tags.some((t) => t.toLowerCase() === 'rlit')) return true;
  const hay = [sw.install_script_url, sw.install_command, sw.readme_url, sw.llms_txt]
    .filter(Boolean)
    .join(' ');
  return hay.includes('/r_lit/') || hay.includes('dwbmio/r_lit');
}

export function inferCategoryFromHfrog(sw: HfrogSoftwareRecord): {
  category: PipelineCategory;
  accent: 'cyan' | 'magenta' | 'gold' | 'emerald';
} {
  const tags = (Array.isArray(sw.tags) ? sw.tags : []).map((t) => t.toLowerCase());
  const cat = (sw.category || '').toLowerCase();
  if (tags.includes('tool:devtools') || sw.name.includes('debug') || sw.name.includes('log')) {
    return { category: 'debug', accent: 'emerald' };
  }
  if (tags.includes('tool:ops')) {
    return { category: 'ops', accent: 'gold' };
  }
  if (tags.includes('tool:desktop') || cat === 'desktop') {
    return { category: '3d', accent: 'magenta' };
  }
  if (tags.includes('tool:game')) {
    return { category: '2d', accent: 'cyan' };
  }
  return { category: 'ops', accent: 'gold' };
}

export function pickLatestHfrogVersion(sw: HfrogSoftwareRecord): HfrogVersionEntry | undefined {
  const versions = Array.isArray(sw.versions) ? sw.versions : [];
  if (!versions.length) return undefined;
  return versions.find((v) => v.is_latest) || versions[0];
}

export function cleanVersionString(raw?: string | null): string {
  if (!raw) return '0.1.0';
  return raw.replace(/^v/i, '').split('+')[0] || '0.1.0';
}

export function buildFallbackReadmeUrl(sw: HfrogSoftwareRecord): string {
  if (sw.readme_url) return sw.readme_url;
  return `${REPO_URL}/blob/main/${sw.name}/README.md`;
}

export function buildFallbackLlmsUrl(sw: HfrogSoftwareRecord, locale: 'en' | 'zh'): string {
  if (sw.llms_txt) return sw.llms_txt;
  return `${REPO_URL}/blob/main/${sw.name}/${locale === 'zh' ? 'llms_cn.txt' : 'llms.txt'}`;
}

export function buildInstallCmd(sw: HfrogSoftwareRecord): string {
  if (sw.install_command && sw.install_command.trim()) return sw.install_command.trim();
  if (sw.install_script_url && sw.install_script_url.trim()) {
    return `curl -fsSL ${sw.install_script_url.trim()} | bash`;
  }
  return `curl -fsSL ${R2_BASE}/${sw.name}/install.sh | bash`;
}

export async function fetchHfrogSoftwares(signal?: AbortSignal): Promise<HfrogSoftwareRecord[]> {
  const resp = await fetch(HFROG_BASE, {
    method: 'GET',
    headers: { Accept: 'application/json' },
    signal,
  });
  if (!resp.ok) {
    throw new Error(`HFrog HTTP ${resp.status}`);
  }
  const body = (await resp.json()) as { code?: number; data?: unknown };
  if (body.code !== 0 || !Array.isArray(body.data)) {
    throw new Error('Unexpected HFrog payload');
  }
  return body.data as HfrogSoftwareRecord[];
}
