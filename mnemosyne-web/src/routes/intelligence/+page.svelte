<script lang="ts">
  import { getContext, untrack } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import type { AppContext } from '$lib/appContext';
  import OrganizationPanels from '$lib/components/OrganizationPanels.svelte';
  import { fullTime, githubUrl, gradeClass, repoUrl, timeAgo } from '$lib/format';
  import { scoreRows, sortRows, type ScoreColumn } from '$lib/scorecard';
  import { DeliveryViewModel } from '$lib/viewmodels/DeliveryViewModel.svelte';
  import { IntelligenceViewModel } from '$lib/viewmodels/IntelligenceViewModel.svelte';

  const ctx = getContext<AppContext>('app');
  const vm = new IntelligenceViewModel(ctx.intelligenceApi);
  const deliveryVm = new DeliveryViewModel(ctx.intelligenceApi);
  const ROWS = 15;
  const COLUMNS: { id: ScoreColumn; label: string }[] = [
    { id: 'name', label: 'Repository' },
    { id: 'overall', label: 'Health' },
    { id: 'cycleDays', label: 'Typical time to close' },
    { id: 'lateMilestones', label: 'Late milestones' }
  ];

  let filter = $state('');
  let showAll = $state(false);
  let sortBy = $state<ScoreColumn>('overall');
  let descending = $state(false);

  const org = $derived(page.url.searchParams.get('org') ?? '');
  $effect(() => {
    const only = org || undefined;
    untrack(() => {
      void vm.loadPortfolio(only);
      void deliveryVm.loadScorecard(only);
      void vm.loadOrgDetail(only ?? '');
    });
  });
  $effect(() => {
    if (org) untrack(() => void vm.loadOrganizations());
  });

  const all = $derived(vm.overview ? scoreRows(vm.overview.leaderboard, deliveryVm.scorecard) : []);
  const rows = $derived(sortRows(all.filter((r) => r.name.toLowerCase().includes(filter.trim().toLowerCase())), sortBy, descending));
  const shown = $derived(showAll || filter ? rows : rows.slice(0, ROWS));
  const scored = $derived(all.filter((r) => r.overall !== null));
  const average = $derived(scored.length ? Math.round(scored.reduce((sum, r) => sum + (r.overall ?? 0), 0) / scored.length) : null);
  const weak = $derived(scored.filter((r) => gradeClass(r.grade) === 'poor').length);
  const late = $derived(all.reduce((sum, r) => sum + r.lateMilestones, 0));

  const stale = $derived(
    [
      ...vm.stalePrs.map((i) => ({ ...i, kind: 'pull' })),
      ...vm.staleIssues.map((i) => ({ ...i, kind: 'issues' }))
    ].sort((a, b) => b.stale_days - a.stale_days)
  );
  const activity = $derived(
    [
      ...(vm.activity?.recent_pull_requests ?? []).map((i) => ({ ...i, kind: 'pull', state: i.merged ? 'merged' : i.state })),
      ...(vm.activity?.recent_issues ?? []).map((i) => ({ ...i, kind: 'issues' }))
    ].sort((a, b) => b.updated_at.localeCompare(a.updated_at))
  );
  const groups = $derived([
    { title: 'Most active', names: vm.overview?.most_active ?? [], none: 'None' },
    { title: 'Many bugs', names: vm.overview?.bug_heavy ?? [], none: 'None' },
    { title: 'Abandoned', names: vm.overview?.abandoned ?? [], none: 'None' }
  ]);
  const idOf = $derived(new Map(all.map((r) => [r.name, r.id])));

  function sort(column: ScoreColumn) {
    descending = sortBy === column ? !descending : column === 'cycleDays' || column === 'lateMilestones';
    sortBy = column;
  }
</script>

<svelte:head><title>Intelligence · Mnemosyne</title></svelte:head>

<div class="page-head">
  <h1>Engineering Intelligence</h1>
  <span class="grow"></span>
  {#if vm.organizations.length > 1}
    <select aria-label="Organization" value={org} onchange={(e) => goto(e.currentTarget.value ? `?org=${encodeURIComponent(e.currentTarget.value)}` : '?', { noScroll: true, keepFocus: true })}>
      <option value="">All organizations</option>
      {#each vm.organizations as o (o)}<option value={o}>{o}</option>{/each}
    </select>
  {/if}
</div>

{#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}
{#if deliveryVm.error}<p class="error" role="alert">{deliveryVm.error}</p>{/if}
{#if vm.busy && !vm.overview}<p class="muted">Loading…</p>{/if}

{#if vm.overview}
  <div class="kpis">
    <div class="kpi"><strong>{average ?? '—'}</strong><span>average health, of 100</span></div>
    <div class="kpi"><strong>{weak}</strong><span>repositories graded D or F</span></div>
    <div class="kpi"><strong>{late}</strong><span>late milestones</span></div>
    <div class="kpi"><strong>{vm.overview.scored}</strong><span>of {vm.overview.total_repositories} repositories scored</span></div>
  </div>

  <section class="panel scores" class:busy={vm.busy}>
    <header>
      <h2>Repositories</h2>
      <span class="subtle small">health here leaves out tests and CI</span>
      <span class="grow"></span>
      <input type="search" aria-label="Filter repositories" placeholder="Filter…" bind:value={filter} />
    </header>
    <div class="scroll-x">
      <table>
        <thead>
          <tr>
            {#each COLUMNS as c (c.id)}
              <th aria-sort={sortBy === c.id ? (descending ? 'descending' : 'ascending') : undefined}>
                <button class="sort" onclick={() => sort(c.id)}>{c.label}<span aria-hidden="true">{sortBy === c.id ? (descending ? ' ↓' : ' ↑') : ''}</span></button>
              </th>
            {/each}
            <th class="wide-only">Open issues are</th>
          </tr>
        </thead>
        <tbody>
          {#each shown as row (row.id)}
            <tr class="score-row">
              <td><a href={repoUrl(row.id)}>{row.name}</a></td>
              <td>
                {#if row.overall !== null}
                  <span class="health"><span class="grade-chip {gradeClass(row.grade)}">{row.grade}</span><span class="num">{Math.round(row.overall)}</span></span>
                {:else}<span class="subtle">not enough data</span>{/if}
              </td>
              <td class="num">{row.cycleDays === null ? '—' : `${row.cycleDays} days`}</td>
              <td>{#if row.lateMilestones}<span class="state err">{row.lateMilestones}</span>{:else}<span class="subtle">none</span>{/if}</td>
              <td class="wide-only muted">{row.backlog ?? 'too little history'}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if !shown.length}<p class="empty">No repositories match.</p>{/if}
    {#if !filter && rows.length > ROWS}
      <p class="more"><button class="secondary" onclick={() => (showAll = !showAll)}>{showAll ? `Show ${ROWS}` : `Show all ${rows.length}`}</button></p>
    {/if}
  </section>

  <div class="columns">
    <section class="panel">
      <header><h2>Needs attention</h2><span class="subtle small">no activity for over 30 days</span></header>
      <ul class="items">
        {#each stale.slice(0, 8) as item (item.kind + item.repository_id + item.number)}
          <li>
            <a href={`${githubUrl(item.full_name)}/${item.kind}/${item.number}`} target="_blank" rel="noreferrer">{item.title}</a>
            <span class="subtle small">{item.full_name} #{item.number}, {item.kind === 'pull' ? 'pull request' : 'issue'}, {item.stale_days} days</span>
          </li>
        {:else}<li class="muted">Nothing is waiting.</li>{/each}
      </ul>
    </section>
    <section class="panel">
      <header><h2>Recent activity</h2></header>
      <ul class="items">
        {#each activity.slice(0, 8) as item (item.kind + item.repository_id + item.number)}
          <li>
            <a href={`${githubUrl(item.full_name)}/${item.kind}/${item.number}`} target="_blank" rel="noreferrer">{item.title}</a>
            <span class="subtle small" title={fullTime(item.updated_at)}>{item.full_name} #{item.number}, {item.state}, {timeAgo(item.updated_at)}</span>
          </li>
        {:else}<li class="muted">No recent activity.</li>{/each}
      </ul>
    </section>
  </div>

  <section class="panel groups">
    {#each groups as group (group.title)}
      <div>
        <h3>{group.title}</h3>
        {#each group.names as name (name)}<a class="small" href={repoUrl(idOf.get(name) ?? '')}>{name}</a>
        {:else}<span class="subtle small">{group.none}</span>{/each}
      </div>
    {/each}
  </section>
{/if}

{#if org}<OrganizationPanels {vm} />{/if}

<style>
  .scores {
    transition: opacity 0.15s;
  }
  .busy {
    opacity: 0.55;
  }
  .scores td a,
  .items a {
    color: var(--tx);
    font-weight: 500;
  }
  .scores td a:hover,
  .items a:hover {
    color: var(--ac);
  }
  .sort {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    font: inherit;
    letter-spacing: inherit;
    text-transform: inherit;
  }
  .sort:hover {
    color: var(--tx);
  }
  header input {
    padding: 0.3rem 0.6rem;
  }
  .health {
    display: inline-flex;
    align-items: center;
    gap: 0.6rem;
  }
  .more {
    margin: 0;
    padding: 0.7rem;
    text-align: center;
    border-top: 1px solid var(--line);
  }
  .items {
    list-style: none;
    margin: 0;
    padding: 0.3rem 0;
  }
  .items li {
    padding: 0.45rem 1rem;
  }
  .items a,
  .items span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .groups {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 1rem;
    padding: 1rem;
  }
  .groups h3 {
    font-size: 0.82rem;
    margin-bottom: 0.4rem;
  }
  .groups a {
    display: block;
    color: var(--tx2);
    padding: 0.15rem 0;
  }
</style>
