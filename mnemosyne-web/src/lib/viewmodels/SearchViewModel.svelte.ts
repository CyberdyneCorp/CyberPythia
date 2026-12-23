/** Portfolio-wide search across repositories (spec: web-ui). */
import { ApiError } from '$lib/api/http';
import type { IntelligenceApi, RepositoriesApi } from '$lib/api/mnemosyneApi';
import type { RepositoryBrief, SearchResult } from '$lib/models';

export const KINDS = [
  { id: 'docs', label: 'Docs' },
  { id: 'code', label: 'Code' },
  { id: 'issues', label: 'Issues' },
  { id: 'repositories', label: 'Repositories' }
] as const;

export type Kind = (typeof KINDS)[number]['id'];

export class SearchViewModel {
  query = $state('');
  kind = $state<Kind>('docs');
  organization = $state('');
  organizations = $state<string[]>([]);
  results = $state<SearchResult[]>([]);
  repos = $state<RepositoryBrief[]>([]);
  busy = $state(false);
  searched = $state(false);
  error = $state<string | null>(null);

  /** The latest search. Answers to earlier ones are dropped. */
  private latest = 0;

  constructor(
    private intelligenceApi: IntelligenceApi,
    private repositoriesApi: RepositoriesApi
  ) {}

  /** Populate the organization dropdown from indexed repo owners (best-effort). */
  async loadOrganizations(): Promise<void> {
    try {
      const repositories = await this.repositoriesApi.listAll();
      this.organizations = Array.from(
        new Set(repositories.map((r) => r.full_name.split('/')[0]))
      ).sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
    } catch {
      // dropdown is a convenience; ignore load failures
    }
  }

  /** What an address asks for: `q`, `kind` and `org`. */
  async runFrom(params: URLSearchParams): Promise<void> {
    this.query = params.get('q') ?? '';
    this.kind = KINDS.find((k) => k.id === params.get('kind'))?.id ?? 'docs';
    this.organization = params.get('org') ?? '';
    await this.run();
  }

  get address(): string {
    const params = new URLSearchParams({ q: this.query.trim(), kind: this.kind });
    if (this.organization) params.set('org', this.organization);
    return `/search?${params}`;
  }

  async run(): Promise<void> {
    const q = this.query.trim();
    if (q.length < 2) return;
    const search = ++this.latest;
    this.busy = true;
    this.error = null;
    this.results = [];
    this.repos = [];
    let show: () => void;
    try {
      show = await this.ask(q);
    } catch (error) {
      show = () => (this.error = error instanceof ApiError ? error.message : 'search failed');
    }
    if (search !== this.latest) return;
    show();
    this.busy = false;
    this.searched = true;
  }

  /** Ask the API; the result shows the answer. */
  private async ask(q: string): Promise<() => void> {
    if (this.kind === 'repositories') {
      const { repositories } = await this.repositoriesApi.find(q);
      return () => (this.repos = repositories);
    }
    const { results } = await this.intelligenceApi.search(q, this.kind, this.organization || undefined);
    return () => (this.results = results);
  }
}
