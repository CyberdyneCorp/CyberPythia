import { describe, expect, it } from 'vitest';
import { ApiError } from '$lib/api/http';
import type { Repository } from '$lib/models';
import { AuthViewModel } from './AuthViewModel.svelte';
import { PagedList } from './PagedList.svelte';
import { QuickSearchViewModel } from './QuickSearchViewModel.svelte';
import { RepositoryDetailViewModel, tabFrom } from './RepositoryDetailViewModel.svelte';
import { RepositoryListViewModel } from './RepositoryListViewModel.svelte';
import { SearchViewModel } from './SearchViewModel.svelte';

function repo(id: string, more: Partial<Repository> = {}): Repository {
  return {
    id,
    full_name: `org/${id}`,
    description: null,
    visibility: 'private',
    default_branch: 'main',
    primary_language: null,
    archived: false,
    enabled: true,
    indexing_mode: 'project_intelligence',
    last_synced_at: null,
    ...more
  };
}

/** Pages with one entry each. */
function pages(total: number, asked: number[] = []) {
  return async (page: number) => {
    asked.push(page);
    return { items: [page], page, page_size: 1, total, next_page: page < total ? page + 1 : null };
  };
}

describe('PagedList', () => {
  it('loads every page, not only the first', async () => {
    const list = new PagedList(pages(3));
    await list.load();
    expect(list.items).toEqual([1, 2, 3]);
    expect(list.next).toBeNull();
  });

  it('stops after ten pages and goes on when asked', async () => {
    const asked: number[] = [];
    const list = new PagedList(pages(12, asked));
    await list.load();
    expect(asked).toHaveLength(10);
    expect(list.next).toBe(11);
    await list.load();
    expect(list.items).toHaveLength(12);
  });

  it('goes on from the page that failed', async () => {
    let fail = true;
    const good = pages(2);
    const list = new PagedList(async (page) => {
      if (page === 2 && fail) throw new Error('limit');
      return good(page);
    });
    await expect(list.load()).rejects.toThrow('limit');
    expect(list.loading).toBe(false);
    fail = false;
    await list.load();
    expect(list.items).toEqual([1, 2]);
  });
});

describe('repository list', () => {
  async function loaded() {
    const repos = [
      repo('a', { last_synced_at: '2026-01-01T00:00:00Z', primary_language: 'Rust' }),
      repo('b', { last_synced_at: '2026-02-01T00:00:00Z' }),
      repo('c', { enabled: false })
    ];
    const vm = new RepositoryListViewModel({ listAll: async () => repos } as never, 1);
    await vm.load();
    const entry = (id: string, overall: number) => ({ repository_id: id, full_name: id, has_data: true, overall, grade: 'C' });
    const job = (id: string, status: string, errors: string[] = []) => ({ id: status, repository_id: id, status, errors });
    await vm.loadStates(
      { portfolio: async () => ({ leaderboard: [entry('a', 80), entry('b', 40)] }) } as never,
      { syncJobs: async () => [job('a', 'failed', ['rate limit']), job('a', 'succeeded'), job('b', 'running')] } as never
    );
    return vm;
  }
  const ids = (vm: RepositoryListViewModel) => vm.filtered.map((r) => r.id);

  it('takes the newest job of each repository', async () => {
    const vm = await loaded();
    expect(vm.syncStateFor('a')).toBe('failed');
    expect(vm.failureOf('a')).toBe('rate limit');
    expect(vm.syncing).toBe(true);
  });

  it('counts and shows the views', async () => {
    const vm = await loaded();
    expect((['indexed', 'failed', 'off', 'all'] as const).map((v) => vm.count(v))).toEqual([2, 1, 1, 3]);
    vm.view = 'failed';
    expect(ids(vm)).toEqual(['a']);
  });

  it('sorts by sync time and by health, and filters by language', async () => {
    const vm = await loaded();
    vm.view = 'indexed';
    vm.order = 'synced';
    expect(ids(vm)).toEqual(['b', 'a']);
    vm.order = 'health';
    expect(ids(vm)).toEqual(['b', 'a']);
    vm.filter = 'rust';
    expect(ids(vm)).toEqual(['a']);
  });

  it('stops asking about a sync that ended only partly', async () => {
    let asked = 0;
    const job = (status: string) => ({ id: 'j', repository_id: 'a', status, steps: [] });
    const api = {
      listAll: async () => [repo('a')],
      sync: async () => job('pending'),
      syncStatus: async () => (asked++, job('degraded'))
    };
    const vm = new RepositoryListViewModel(api as never, 1);
    await vm.load();
    await vm.triggerSync(vm.repositories[0]);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(asked).toBe(1);
    expect(vm.syncStateFor('a')).toBe('degraded');
  });
});

describe('repository page', () => {
  it('leads former tab names to the overview', () => {
    expect(tabFrom('issues')).toBe('issues');
    for (const old of ['metrics', 'capabilities', null]) expect(tabFrom(old)).toBe('overview');
  });

  it('loads a tab once, and again after a failure', async () => {
    let asked = 0;
    const api = {
      openspec: async () => {
        if (++asked === 1) throw new ApiError(429, 'rate_limited', 'slow down');
        return [];
      }
    };
    const vm = new RepositoryDetailViewModel(api as never, 'r', 1);
    await vm.open('openspec');
    expect(vm.error).toBe('slow down');
    await vm.open('openspec');
    await vm.open('openspec');
    expect(vm.error).toBeNull();
    expect(asked).toBe(2);
  });

  it('opens a document by its path', async () => {
    const doc = { id: 'd1', path: 'README.md', title: 'Read me' };
    const api = {
      docs: async () => ({ items: [doc], next_page: null }),
      doc: async () => ({ ...doc, content: '# Hi' })
    };
    const vm = new RepositoryDetailViewModel(api as never, 'r', 1);
    await vm.open('documentation');
    await vm.openDoc('README.md');
    expect(vm.selectedDoc?.content).toBe('# Hi');
    await vm.openDoc('gone.md');
    expect(vm.selectedDoc).toBeNull();
  });
});

describe('search', () => {
  it('runs what the address asks for and writes it back', async () => {
    const calls: unknown[] = [];
    const api = { search: async (...args: unknown[]) => (calls.push(args), { results: [] }) };
    const vm = new SearchViewModel(api as never, {} as never);
    await vm.runFrom(new URLSearchParams('q=row lock&kind=code&org=acme'));
    expect(calls).toEqual([['row lock', 'code', 'acme']]);
    expect(vm.address).toBe('/search?q=row+lock&kind=code&org=acme');
  });

  it('shows the answer to the latest search only', async () => {
    const answers: Record<string, (value: unknown) => void> = {};
    const api = { search: (q: string) => new Promise((resolve) => (answers[q] = resolve)) };
    const vm = new SearchViewModel(api as never, {} as never);
    const first = vm.runFrom(new URLSearchParams('q=first'));
    const second = vm.runFrom(new URLSearchParams('q=second'));
    answers.second({ results: [{ title: 'second' }] });
    await second;
    answers.first({ results: [{ title: 'first' }] });
    await first;
    expect(vm.results.map((r) => r.title)).toEqual(['second']);
    expect(vm.busy).toBe(false);
  });
});

describe('quick search', () => {
  it('offers indexed repositories and searches, and moves around the ends', async () => {
    const vm = new QuickSearchViewModel({ listAll: async () => [repo('api'), repo('off', { enabled: false })] } as never);
    await vm.load();
    expect(vm.items.map((i) => i.href)).toEqual(['/repos/api']);
    vm.type('api');
    expect(vm.items).toHaveLength(4);
    vm.move(-1);
    expect(vm.items[vm.active].href).toBe('/search?q=api&kind=issues');
    vm.move(1);
    expect(vm.active).toBe(0);
  });
});

describe('settings access', () => {
  const session = { getToken: () => 'token', load: () => {} };
  async function admin(listConnections: () => Promise<unknown>) {
    const vm = new AuthViewModel(session as never, {} as never, { listConnections } as never);
    await vm['probeAdmin']();
    return vm.isAdmin;
  }
  const failing = (status: number) => async () => {
    throw new ApiError(status, 'x', 'x');
  };

  it('is hidden only when the server refuses', async () => {
    expect(await admin(async () => [])).toBe(true);
    expect(await admin(failing(403))).toBe(false);
    expect(await admin(failing(503))).toBe(true);
  });
});
