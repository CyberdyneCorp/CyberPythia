/** One row per repository, from the health and the delivery answers. */
import type { DeliveryScorecardEntry, PortfolioEntry } from '$lib/models';

export interface ScoreRow {
  id: string;
  name: string;
  overall: number | null;
  grade: string | null;
  cycleDays: number | null;
  backlog: string | null;
  lateMilestones: number;
}

export type ScoreColumn = 'name' | 'overall' | 'cycleDays' | 'lateMilestones';

export function scoreRows(health: PortfolioEntry[], delivery: DeliveryScorecardEntry[]): ScoreRow[] {
  const deliveryOf = new Map(delivery.map((d) => [d.repository_id, d]));
  return health.map((h) => {
    const d = deliveryOf.get(h.repository_id);
    const shrinking = d?.backlog_shrinking ?? null;
    return {
      id: h.repository_id,
      name: h.full_name,
      overall: h.overall,
      grade: h.grade,
      cycleDays: d?.median_cycle_days ?? null,
      backlog: shrinking === null ? null : shrinking ? 'shrinking' : 'not shrinking',
      lateMilestones: d?.at_risk_milestones ?? 0
    };
  });
}

/** Rows without a value come last in both directions. */
export function sortRows(rows: ScoreRow[], by: ScoreColumn, descending: boolean): ScoreRow[] {
  const sign = descending ? -1 : 1;
  return [...rows].sort((a, b) => {
    const [x, y] = [a[by], b[by]];
    if (x === null || y === null) return Number(x === null) - Number(y === null);
    return sign * (typeof x === 'string' ? x.localeCompare(String(y)) : x - Number(y));
  });
}
