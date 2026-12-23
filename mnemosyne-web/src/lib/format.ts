/** How values read on screen. */
import type { IndexingMode } from '$lib/models';

export const MODES: { value: IndexingMode; label: string; detail: string }[] = [
  { value: 'docs_only', label: 'Docs only', detail: 'README, docs and OpenSpec' },
  { value: 'project_intelligence', label: 'Project', detail: 'Docs, issues and pull requests' },
  { value: 'code_metadata', label: 'Project + file list', detail: 'Also the file tree, without code' },
  { value: 'code_context', label: 'Project + code', detail: 'Also source code, for code search' },
  { value: 'full_context', label: 'Everything', detail: 'All of the above, for agents' }
];

export function modeLabel(mode: string): string {
  return MODES.find((m) => m.value === mode)?.label ?? mode;
}

const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 31_536_000],
  ['month', 2_592_000],
  ['day', 86_400],
  ['hour', 3_600],
  ['minute', 60]
];
const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });

export function timeAgo(iso: string | null, now = Date.now()): string {
  if (!iso) return 'never';
  const seconds = (new Date(iso).getTime() - now) / 1000;
  for (const [unit, size] of UNITS) {
    if (Math.abs(seconds) >= size) return relative.format(Math.trunc(seconds / size), unit);
  }
  return 'just now';
}

export function fullTime(iso: string | null): string {
  return iso ? new Date(iso).toLocaleString() : '';
}

export function duration(seconds: unknown): string {
  if (typeof seconds !== 'number') return '—';
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`;
  if (seconds < 172_800) return `${(seconds / 3600).toFixed(1)} h`;
  return `${(seconds / 86_400).toFixed(1)} days`;
}

export function fileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
}

export function gradeClass(grade: string | null): string {
  if (grade === 'A' || grade === 'B') return 'good';
  if (grade === 'C') return 'fair';
  return grade ? 'poor' : '';
}

/** Address on GitHub. `HEAD` is the default branch. */
export function githubUrl(fullName: string, path = '', firstLine?: number, lastLine?: number): string {
  const base = `https://github.com/${fullName}`;
  if (!path) return base;
  const lines = firstLine ? `#L${firstLine}${lastLine ? `-L${lastLine}` : ''}` : '';
  return `${base}/blob/HEAD/${path.split('/').map(encodeURIComponent).join('/')}${lines}`;
}

/** Address of a page of a repository, with the open tab and what is shown in it. */
export function repoUrl(id: string, tab?: string, extra: Record<string, string> = {}): string {
  const query = new URLSearchParams({ ...(tab && tab !== 'overview' ? { tab } : {}), ...extra });
  return `/repos/${id}${query.size ? `?${query}` : ''}`;
}
