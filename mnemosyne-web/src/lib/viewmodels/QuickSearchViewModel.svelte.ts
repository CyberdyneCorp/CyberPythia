/** Jump to a repository or start a search from anywhere (spec: web-ui). */
import type { RepositoriesApi } from '$lib/api/mnemosyneApi';
import { repoUrl } from '$lib/format';
import type { Repository } from '$lib/models';

export interface QuickItem {
  label: string;
  hint: string;
  href: string;
}

const SHOWN = 8;

export class QuickSearchViewModel {
  query = $state('');
  active = $state(0);
  private repositories = $state<Repository[]>([]);

  constructor(private api: RepositoriesApi) {}

  async load(): Promise<void> {
    if (this.repositories.length) return;
    try {
      this.repositories = (await this.api.listAll()).filter((r) => r.enabled);
    } catch {
      // the search entries still work without the list
    }
  }

  get items(): QuickItem[] {
    const typed = this.query.trim();
    const needle = typed.toLowerCase();
    const found = this.repositories
      .filter((r) => r.full_name.toLowerCase().includes(needle))
      .slice(0, SHOWN)
      .map((r) => ({ label: r.full_name, hint: 'Repository', href: repoUrl(r.id) }));
    if (typed.length < 2) return found;
    const search = (kind: string, hint: string) => ({
      label: `Search ${hint} for “${typed}”`,
      hint: 'All repositories',
      href: `/search?${new URLSearchParams({ q: typed, kind })}`
    });
    return [...found, search('docs', 'docs'), search('code', 'code'), search('issues', 'issues')];
  }

  type(query: string): void {
    this.query = query;
    this.active = 0;
  }

  move(step: number): void {
    const count = this.items.length;
    if (count) this.active = (this.active + step + count) % count;
  }
}
