/** Repository dashboard state: selection, sync trigger, live status (spec: web-ui). */
import { ApiError } from '$lib/api/http';
import type { GitHubApi, IntelligenceApi, RepositoriesApi } from '$lib/api/mnemosyneApi';
import { modeLabel } from '$lib/format';
import type { IndexingMode, Repository, SyncJob, SyncJobSummary } from '$lib/models';

const POLL_INTERVAL_MS = 2500;
const UNFINISHED = ['pending', 'running'];

export type View = 'indexed' | 'failed' | 'off' | 'all';
export type Order = 'name' | 'synced' | 'health';
export interface Grade {
  overall: number | null;
  grade: string | null;
}

export class RepositoryListViewModel {
  repositories = $state<Repository[]>([]);
  syncJobs = $state<Record<string, SyncJob>>({});
  loading = $state(false);
  error = $state<string | null>(null);
  filter = $state('');
  organizationFilter = $state('');
  view = $state<View>('all');
  order = $state<Order>('name');
  /** Ids ticked for a bulk action. */
  selected = $state<string[]>([]);
  grades = $state<Record<string, Grade>>({});
  /** The latest job of each repository, also those that other people or the nightly run started. */
  private lastJobs = $state<Record<string, SyncJobSummary>>({});

  constructor(
    private api: RepositoriesApi,
    private pollIntervalMs: number = POLL_INTERVAL_MS
  ) {}

  async load(): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      const repos = await this.api.listAll();
      // indexed repositories first, then alphabetical (345+ discovered repos
      // buried the enabled ones on the deployed dashboard)
      this.repositories = repos.sort((a, b) =>
        a.enabled === b.enabled
          ? a.full_name.localeCompare(b.full_name)
          : a.enabled
            ? -1
            : 1
      );
    } catch (error) {
      this.error = error instanceof ApiError ? error.message : 'failed to load repositories';
    } finally {
      this.loading = false;
    }
  }

  /** Distinct organization logins (owners) present in the loaded repositories, sorted. */
  get organizations(): string[] {
    const owners = new Set(this.repositories.map((r) => r.full_name.split('/')[0]));
    return [...owners].sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
  }

  /** What the organization and text filters leave, in every view. */
  private get matching(): Repository[] {
    const needle = this.filter.trim().toLowerCase();
    const org = this.organizationFilter;
    return this.repositories.filter((r) => {
      if (org && r.full_name.split('/')[0] !== org) return false;
      const text = [r.full_name, r.description, r.primary_language, modeLabel(r.indexing_mode)];
      return text.join('\n').toLowerCase().includes(needle);
    });
  }

  private isIn(view: View, r: Repository): boolean {
    if (view === 'indexed') return r.enabled;
    if (view === 'off') return !r.enabled;
    if (view === 'failed') return r.enabled && this.syncStateFor(r.id) === 'failed';
    return true;
  }

  count(view: View): number {
    return this.matching.filter((r) => this.isIn(view, r)).length;
  }

  get filtered(): Repository[] {
    const shown = this.matching.filter((r) => this.isIn(this.view, r));
    if (this.order === 'synced') {
      return shown.sort((a, b) => (b.last_synced_at ?? '').localeCompare(a.last_synced_at ?? ''));
    }
    if (this.order === 'health') {
      const score = (r: Repository) => this.grades[r.id]?.overall ?? Infinity;
      return shown.sort((a, b) => score(a) - score(b));
    }
    return shown;
  }

  /** Health grades and sync states. Best effort: the list works without them. */
  async loadStates(intelligence: IntelligenceApi, github: GitHubApi): Promise<void> {
    await Promise.allSettled([
      intelligence.portfolio().then(({ leaderboard }) => {
        this.grades = Object.fromEntries(leaderboard.map((e) => [e.repository_id, e]));
      }),
      this.loadJobs(github)
    ]);
  }

  async loadJobs(github: GitHubApi): Promise<void> {
    const newestFirst = await github.syncJobs();
    this.lastJobs = Object.fromEntries(newestFirst.reverse().map((j) => [j.repository_id, j]));
  }

  get syncing(): boolean {
    return Object.values(this.lastJobs).some((job) => UNFINISHED.includes(job.status));
  }

  failureOf(id: string): string {
    return this.lastJobs[id]?.errors[0] ?? '';
  }

  toggleSelected(id: string): void {
    this.selected = this.selected.includes(id)
      ? this.selected.filter((s) => s !== id)
      : [...this.selected, id];
  }

  async setSelection(repo: Repository, enabled: boolean, mode?: IndexingMode): Promise<void> {
    this.error = null;
    try {
      const updated = await this.api.updateSelection(repo.id, enabled, mode);
      this.repositories = this.repositories.map((r) => (r.id === updated.id ? updated : r));
    } catch (error) {
      this.error = error instanceof ApiError ? error.message : 'could not change the repository';
    }
  }

  busyBulk = $state(false);

  /** Enable/disable indexing for the ticked repositories, or all shown ones, in one request. */
  async bulkSetSelection(enabled: boolean, mode?: IndexingMode): Promise<void> {
    const ticked = this.filtered.filter((r) => this.selected.includes(r.id));
    const targets = ticked.length ? ticked : this.filtered;
    if (!targets.length || this.busyBulk) return;
    this.busyBulk = true;
    this.error = null;
    try {
      await this.api.bulkSelection(
        targets.map((r) => r.id),
        enabled,
        mode
      );
      const ids = new Set(targets.map((r) => r.id));
      this.selected = [];
      this.repositories = this.repositories.map((r) =>
        ids.has(r.id)
          ? { ...r, enabled, indexing_mode: enabled ? (mode ?? r.indexing_mode) : r.indexing_mode }
          : r
      );
    } catch (error) {
      this.error = error instanceof ApiError ? error.message : 'bulk update failed';
    } finally {
      this.busyBulk = false;
    }
  }

  async triggerSync(repo: Repository): Promise<void> {
    this.error = null;
    try {
      const job = await this.api.sync(repo.id);
      this.syncJobs = { ...this.syncJobs, [repo.id]: job };
      void this.pollUntilDone(repo.id);
    } catch (error) {
      if (error instanceof ApiError && error.code === 'sync_already_running') {
        void this.pollUntilDone(repo.id);
      } else {
        this.error = error instanceof ApiError ? error.message : 'sync failed';
      }
    }
  }

  /** Poll sync status until it settles; refresh the repo row at the end. */
  async pollUntilDone(repoId: string): Promise<void> {
    for (;;) {
      const job = await this.api.syncStatus(repoId);
      if (job) this.syncJobs = { ...this.syncJobs, [repoId]: job };
      if (!job || !UNFINISHED.includes(job.status)) break;
      await new Promise((resolve) => setTimeout(resolve, this.pollIntervalMs));
    }
    await this.load();
  }

  syncStateFor(repoId: string): string | null {
    return this.syncJobs[repoId]?.status ?? this.lastJobs[repoId]?.status ?? null;
  }
}
