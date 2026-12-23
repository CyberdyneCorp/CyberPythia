/** Filters shared by the lists of issues and pull requests. */
import type { Issue, PullRequest } from '$lib/models';

type Item = Issue | PullRequest;

export const STATES = {
  issues: ['open', 'closed', 'all'],
  pulls: ['open', 'merged', 'closed', 'all']
};

/** A merged pull request is not merely closed. */
export function stateOf(item: Item): string {
  return 'merged' in item && item.merged ? 'merged' : item.state;
}

export function labelsOf(items: Item[]): string[] {
  return [...new Set(items.flatMap((i) => ('labels' in i ? i.labels : [])))].sort((a, b) => a.localeCompare(b));
}

export function filterWork(items: Item[], by: { text: string; label: string; state: string }): Item[] {
  const needle = by.text.trim().toLowerCase();
  return items.filter((item) => {
    if (by.state !== 'all' && stateOf(item) !== by.state) return false;
    if (by.label && !('labels' in item && item.labels.includes(by.label))) return false;
    return `#${item.number}\n${item.title}\n${item.author ?? ''}`.toLowerCase().includes(needle);
  });
}
