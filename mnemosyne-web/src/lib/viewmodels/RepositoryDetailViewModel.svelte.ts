/** Repository detail tabs state (spec: web-ui). Each tab loads when it is first opened. */
import { ApiError } from '$lib/api/http';
import type { RepositoriesApi } from '$lib/api/mnemosyneApi';
import { PagedList } from './PagedList.svelte';
import type {
  AgentMemory,
  Document,
  DocumentSummary,
  FeatureDocument,
  Issue,
  Metrics,
  OpenSpecChange,
  PullRequest,
  RepositoryCapabilities,
  RepositorySummary,
  SourceFile,
  SyncJob
} from '$lib/models';

export const TABS = [
  { id: 'overview', label: 'Overview' },
  { id: 'agent-context', label: 'Ask' },
  { id: 'code-context', label: 'Code search' },
  { id: 'documentation', label: 'Docs' },
  { id: 'openspec', label: 'OpenSpec' },
  { id: 'issues', label: 'Issues' },
  { id: 'pull-requests', label: 'Pull requests' },
  { id: 'files', label: 'Files' },
  { id: 'memory', label: 'Memory' }
] as const;

export type Tab = (typeof TABS)[number]['id'];

/** The tab of an address. Former tabs, which old links still name, are now in the overview. */
export function tabFrom(name: string | null): Tab {
  return TABS.find((t) => t.id === name)?.id ?? 'overview';
}

const POLL_INTERVAL_MS = 2500;

export class RepositoryDetailViewModel {
  tab = $state<Tab>('overview');
  summary = $state<RepositorySummary | null>(null);
  capabilities = $state<RepositoryCapabilities | null>(null);
  featureDoc = $state<FeatureDocument | null>(null);
  featureDocBusy = $state(false);
  docs: PagedList<DocumentSummary>;
  selectedDoc = $state<Document | null>(null);
  openspec = $state<OpenSpecChange[]>([]);
  issues: PagedList<Issue>;
  pullRequests: PagedList<PullRequest>;
  files: PagedList<SourceFile>;
  metrics = $state<Metrics | null>(null);
  memories = $state<AgentMemory[]>([]);
  error = $state<string | null>(null);
  loading = $state(false);
  job = $state<SyncJob | null>(null);
  private opened = new Set<Tab>();
  private closed = false;

  constructor(
    private api: RepositoriesApi,
    public repoId: string,
    private pollIntervalMs = POLL_INTERVAL_MS
  ) {
    this.docs = new PagedList((page) => api.docs(repoId, page));
    this.issues = new PagedList((page) => api.issues(repoId, page));
    this.pullRequests = new PagedList((page) => api.pullRequests(repoId, page));
    this.files = new PagedList((page) => api.files(repoId, page));
  }

  /** What every tab shows: the repository and its sync. */
  async loadHeader(): Promise<void> {
    try {
      this.summary = await this.api.summary(this.repoId);
      this.job = await this.api.syncStatus(this.repoId);
      if (this.syncing) void this.followSync();
    } catch (error) {
      this.error = this.message(error, 'failed to load the repository');
    }
  }

  async open(tab: Tab): Promise<void> {
    this.tab = tab;
    if (this.opened.has(tab)) return;
    this.opened.add(tab);
    this.error = null;
    this.loading = true;
    try {
      await this.loadTab(tab);
    } catch (error) {
      this.opened.delete(tab);
      this.error = this.message(error, `failed to load ${tab}`);
    } finally {
      this.loading = false;
    }
  }

  private async loadTab(tab: Tab): Promise<void> {
    switch (tab) {
      case 'overview':
        [this.capabilities, this.metrics] = await Promise.all([
          this.api.capabilities(this.repoId),
          this.api.metrics(this.repoId).catch(() => null) // none before the first sync
        ]);
        break;
      case 'documentation':
        return this.docs.load();
      case 'openspec':
        this.openspec = await this.api.openspec(this.repoId);
        break;
      case 'issues':
        return this.issues.load();
      case 'pull-requests':
        return this.pullRequests.load();
      case 'files':
        return this.files.load();
      case 'memory':
        this.memories = (await this.api.memories(this.repoId)).memories;
    }
  }

  private message(error: unknown, otherwise: string): string {
    return error instanceof ApiError ? error.message : otherwise;
  }

  get syncing(): boolean {
    return this.job?.status === 'pending' || this.job?.status === 'running';
  }

  async sync(): Promise<void> {
    this.error = null;
    try {
      this.job = await this.api.sync(this.repoId);
      await this.followSync();
    } catch (error) {
      this.error = this.message(error, 'sync failed');
    }
  }

  /** Watch the running sync; show its results at the end. */
  private async followSync(): Promise<void> {
    while (this.syncing && !this.closed) {
      await new Promise((resolve) => setTimeout(resolve, this.pollIntervalMs));
      this.job = await this.api.syncStatus(this.repoId).catch(() => this.job);
    }
    if (!this.closed) this.summary = await this.api.summary(this.repoId).catch(() => this.summary);
  }

  /** The page was left. */
  close(): void {
    this.closed = true;
  }

  async generateFeatureDoc(): Promise<void> {
    if (this.featureDocBusy) return;
    this.featureDocBusy = true;
    this.error = null;
    try {
      this.featureDoc = await this.api.featureDocument(this.repoId);
    } catch (error) {
      this.error = error instanceof ApiError ? error.message : 'failed to generate document';
    } finally {
      this.featureDocBusy = false;
    }
  }

  async addMemory(content: string, kind: string): Promise<boolean> {
    if (!content.trim()) return false;
    this.error = null;
    try {
      const created = await this.api.createMemory(this.repoId, content.trim(), kind);
      this.memories = [created, ...this.memories];
      return true;
    } catch (error) {
      this.error = error instanceof ApiError ? error.message : 'failed to save memory';
      return false;
    }
  }

  async deleteMemory(memoryId: string): Promise<void> {
    this.error = null;
    try {
      await this.api.deleteMemory(this.repoId, memoryId);
      this.memories = this.memories.filter((m) => m.id !== memoryId);
    } catch (error) {
      this.error = error instanceof ApiError ? error.message : 'failed to delete memory';
    }
  }

  /** Links name documents by their path. */
  async openDoc(path: string | null): Promise<void> {
    const found = this.docs.items.find((d) => d.path === path);
    if (!found) {
      this.selectedDoc = null;
      return;
    }
    if (this.selectedDoc?.id === found.id) return;
    try {
      this.selectedDoc = await this.api.doc(this.repoId, found.id);
    } catch (error) {
      this.error = this.message(error, 'failed to load the document');
    }
  }
}
