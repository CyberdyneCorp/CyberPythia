import { describe, expect, it } from 'vitest';
import { packAsMarkdown } from './contextPack';
import { folderAt } from './folder';
import { duration, fileSize, githubUrl, gradeClass, repoUrl, timeAgo } from './format';
import type { ContextPack, Issue, PullRequest, SourceFile } from './models';
import { scoreRows, sortRows } from './scorecard';
import { filterWork, labelsOf, stateOf } from './workItems';

describe('format', () => {
  it('says how long ago something was', () => {
    const now = Date.parse('2026-06-10T12:00:00Z');
    expect(timeAgo(null)).toBe('never');
    expect(timeAgo('2026-06-10T11:59:40Z', now)).toBe('just now');
    expect(timeAgo('2026-06-10T09:00:00Z', now)).toBe('3 hours ago');
    expect(timeAgo('2026-06-09T11:00:00Z', now)).toBe('yesterday');
    expect(timeAgo('2026-06-13T12:00:00Z', now)).toBe('in 3 days');
  });

  it('shows durations, sizes and grades', () => {
    expect([null, 600, 7200, 864000].map(duration)).toEqual(['—', '10 min', '2.0 h', '10.0 days']);
    expect([12, 2048, 3 * 1024 ** 2].map(fileSize)).toEqual(['12 B', '2.0 KB', '3.0 MB']);
    expect(['A', 'C', 'F', null].map(gradeClass)).toEqual(['good', 'fair', 'poor', '']);
  });

  it('builds addresses with special characters', () => {
    expect(githubUrl('o/r', 'a b/#1.py', 3, 9)).toBe('https://github.com/o/r/blob/HEAD/a%20b/%231.py#L3-L9');
    expect(repoUrl('1', 'overview')).toBe('/repos/1');
    expect(repoUrl('1', 'documentation', { doc: 'a&b.md' })).toBe('/repos/1?tab=documentation&doc=a%26b.md');
  });
});

it('shows one folder of a flat list', () => {
  const files = ['src/b/x.ts', 'src/b/y.ts', 'src/a.ts', 'srcs.md', 'README.md'].map((path) => ({ path }) as SourceFile);
  const root = folderAt(files, '');
  expect(root.folders).toEqual([{ name: 'src', path: 'src', files: 3 }]);
  expect(root.files.map((f) => f.path)).toEqual(['README.md', 'srcs.md']);
  const src = folderAt(files, 'src');
  expect(src.folders.map((f) => f.path)).toEqual(['src/b']);
  expect(src.files.map((f) => f.path)).toEqual(['src/a.ts']);
});

it('filters issues and pull requests', () => {
  const issue = (number: number, title: string, state: string, labels: string[], author: string | null) =>
    ({ number, title, state, labels, author }) as Issue;
  const items = [issue(1, 'Login fails', 'open', ['bug'], 'ana'), issue(12, 'Add export', 'closed', ['feature', 'api'], null)];
  const found = (text: string, label = '', state = 'all') => filterWork(items, { text, label, state }).map((i) => i.number);
  expect(found('')).toEqual([1, 12]);
  expect(found('LOGIN')).toEqual([1]);
  expect(found('#12')).toEqual([12]);
  expect(found('ana')).toEqual([1]);
  expect(found('', 'api')).toEqual([12]);
  expect(found('', '', 'open')).toEqual([1]);
  expect(labelsOf(items)).toEqual(['api', 'bug', 'feature']);
  expect(stateOf({ state: 'closed', merged: true } as PullRequest)).toBe('merged');
});

it('joins health and delivery, with unknown values last', () => {
  const health = [
    { repository_id: '1', full_name: 'o/a', has_data: true, overall: 80, grade: 'B' },
    { repository_id: '2', full_name: 'o/b', has_data: false, overall: null, grade: null },
    { repository_id: '3', full_name: 'o/c', has_data: true, overall: 40, grade: 'F' }
  ];
  const delivery = [{ repository_id: '1', median_cycle_days: 3, backlog_shrinking: false, at_risk_milestones: 2 }];
  const rows = scoreRows(health as never, delivery as never);
  expect(rows[0]).toMatchObject({ cycleDays: 3, backlog: 'not shrinking', lateMilestones: 2 });
  expect(rows[1]).toMatchObject({ cycleDays: null, backlog: null, lateMilestones: 0 });
  expect(sortRows(rows, 'overall', false).map((r) => r.id)).toEqual(['3', '1', '2']);
  expect(sortRows(rows, 'overall', true).map((r) => r.id)).toEqual(['1', '3', '2']);
});

it('writes a context pack as Markdown, without empty sections', () => {
  const pack = {
    query: 'Fix login', repository_summary: 'An app.', risks: [], suggested_next_steps: ['Add a test'],
    relevant_files: [{ path: 'a.ts' }], relevant_docs: [], relevant_openspec_changes: [],
    relevant_issues: [{ number: 4, title: 'Bug', state: 'open' }], relevant_pull_requests: []
  } as unknown as ContextPack;
  const text = packAsMarkdown(pack, 'o/r');
  expect(text).toContain('## Files\n\n- `a.ts`');
  expect(text).toContain('- #4 Bug (open)');
  expect(text).not.toContain('Risks');
});
