<script lang="ts">
  import { page } from '$app/state';
  import MoreEntries from '$lib/components/MoreEntries.svelte';
  import { duration, fullTime, githubUrl, timeAgo } from '$lib/format';
  import type { Issue, PullRequest } from '$lib/models';
  import type { PagedList } from '$lib/viewmodels/PagedList.svelte';
  import { filterWork, labelsOf, STATES, stateOf } from '$lib/workItems';

  let {
    kind,
    list,
    fullName
  }: { kind: 'issues' | 'pulls'; list: PagedList<Issue> | PagedList<PullRequest>; fullName: string } = $props();

  const ROWS = 200;
  let text = $state(page.url.searchParams.get('q') ?? '');
  let wanted = $state(page.url.searchParams.get('q') ? 'all' : 'open');
  let label = $state('');
  let rows = $state(ROWS);

  const items = $derived(list.items as (Issue | PullRequest)[]);
  const labels = $derived(labelsOf(items));
  const byText = $derived(filterWork(items, { text, label, state: 'all' }));
  const shown = $derived(filterWork(byText, { text: '', label: '', state: wanted }));
  const path = $derived(kind === 'issues' ? 'issues' : 'pull');
</script>

<div class="toolbar">
  <input class="search" type="search" aria-label="Filter" placeholder="Filter by title, number or author" bind:value={text} />
  {#if labels.length}
    <select bind:value={label} aria-label="Label">
      <option value="">All labels</option>
      {#each labels as l (l)}<option value={l}>{l}</option>{/each}
    </select>
  {/if}
  <div class="segments" role="group" aria-label="State">
    {#each STATES[kind] as s (s)}
      <button aria-pressed={wanted === s} onclick={() => (wanted = s)}>
        {s[0].toUpperCase() + s.slice(1)} <span class="subtle num">{filterWork(byText, { text: '', label: '', state: s }).length}</span>
      </button>
    {/each}
  </div>
</div>

<div class="panel">
  <div class="scroll-x">
    <table>
      <thead>
        <tr>
          <th>{kind === 'issues' ? 'Issue' : 'Pull request'}</th><th>State</th><th class="wide-only">Author</th>
          {#if kind === 'pulls'}<th class="wide-only">Lines</th>{/if}
          <th class="wide-only">Opened</th><th>{kind === 'issues' ? 'Closed after' : 'Merged after'}</th>
        </tr>
      </thead>
      <tbody>
        {#each shown.slice(0, rows) as item (item.number)}
          {@const now = stateOf(item)}
          <tr>
            <td>
              <a class="title" href={`${githubUrl(fullName)}/${path}/${item.number}`} target="_blank" rel="noreferrer">{item.title}</a>
              <span class="subtle small num">#{item.number}</span>
              {#if 'labels' in item && item.labels.length}
                <div class="chips">{#each item.labels as l (l)}<button class="chip" onclick={() => (label = l)}>{l}</button>{/each}</div>
              {/if}
            </td>
            <td><span class="state {now === 'open' ? 'warn' : now === 'closed' && kind === 'pulls' ? 'err' : 'ok'}">{now}</span></td>
            <td class="muted wide-only">{item.author ?? ''}</td>
            {#if 'additions' in item}<td class="muted num wide-only">+{item.additions} −{item.deletions}</td>{/if}
            <td class="muted wide-only" title={fullTime(item.created_at)}>{timeAgo(item.created_at)}</td>
            <td class="muted num">{duration('merged' in item ? item.time_to_merge_seconds : item.resolution_time_seconds)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if !shown.length && !list.loading}<p class="empty">{items.length ? 'Nothing matches these filters.' : 'Nothing is indexed here.'}</p>{/if}
  {#if shown.length > rows}
    <p class="empty"><button class="secondary" onclick={() => (rows += ROWS)}>Show {Math.min(ROWS, shown.length - rows)} more</button></p>
  {/if}
  <MoreEntries list={list as PagedList<Issue | PullRequest>} />
</div>

<style>
  .title {
    color: var(--tx);
    font-weight: 500;
  }
  .title:hover {
    color: var(--ac);
  }
  .chips {
    margin-top: 0.3rem;
  }
  button.chip {
    background: none;
    border: 1px solid var(--line2);
    font-weight: 400;
    color: var(--tx2);
  }
</style>
