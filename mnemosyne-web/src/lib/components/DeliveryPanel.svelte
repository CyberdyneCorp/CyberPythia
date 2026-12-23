<script lang="ts">
  import type { IntelligenceApi } from '$lib/api/mnemosyneApi';
  import TrendChart from '$lib/components/TrendChart.svelte';
  import { duration } from '$lib/format';
  import { RepositoryDeliveryViewModel } from '$lib/viewmodels/DeliveryViewModel.svelte';

  let { api, repoId }: { api: IntelligenceApi; repoId: string } = $props();
  const vm = new RepositoryDeliveryViewModel(api, repoId);

  $effect(() => {
    void vm.load();
  });
</script>

{#snippet bars(values: Record<string, number>, unit = '')}
  {@const most = Math.max(...Object.values(values), 1)}
  {#each Object.entries(values) as [name, count] (name)}
    <div class="bar">
      <span class="muted">{name.replaceAll('_', ' ')}{unit}</span>
      <span><span class="fill" style:width={`${(count / most) * 100}%`}></span></span>
      <span class="num">{count}</span>
    </div>
  {/each}
{/snippet}

<section class="panel">
  <header><h2>Open issues over time</h2></header>
  <div class="body">
    {#if vm.throughput?.has_data && vm.throughput.points.length > 1}
      <TrendChart points={vm.throughput.points} />
    {:else if vm.throughput}
      <p class="muted">Not enough history yet. Each daily sync adds a point.</p>
    {:else if vm.error}<p class="error">{vm.error}</p>
    {:else}<p class="muted">Loading…</p>{/if}
    {#if vm.forecast?.projected_clear_date}
      <p class="small muted">At this pace, all open issues are closed by {vm.forecast.projected_clear_date}.</p>
    {/if}
  </div>
</section>

<section class="panel">
  <header><h2>Delivery</h2></header>
  <div class="body">
    {#if vm.flow && !vm.flow.has_data}
      <p class="muted">No issues or pull requests captured yet.</p>
    {/if}
    {#if vm.flow?.has_data}
      <h3>Time to close an issue</h3>
      <div class="times">
        <div><strong>{duration(vm.flow.resolution_seconds.p50)}</strong><span class="muted small">half of them</span></div>
        <div><strong>{duration(vm.flow.resolution_seconds.p85)}</strong><span class="muted small">85% of them</span></div>
        <div><strong>{duration(vm.flow.resolution_seconds.p95)}</strong><span class="muted small">95% of them</span></div>
      </div>
      <h3>Age of open issues</h3>
      {@render bars(vm.flow.issue_aging, ' days')}
      <p class="small muted">{vm.flow.wip_issues} issues are open, {vm.flow.untriaged_issues} of them untriaged.</p>
    {/if}
    {#if vm.workMix?.has_data}
      <h3>Kind of work</h3>
      {@render bars(vm.workMix.distribution)}
    {/if}
    {#if vm.milestones.length}
      <h3>Milestones</h3>
      <div class="scroll-x">
        <table>
          <thead><tr><th>Milestone</th><th>Done</th><th>Due</th><th>Expected</th></tr></thead>
          <tbody>
            {#each vm.milestones as m (m.number)}
              <tr>
                <td>{m.title}</td>
                <td class="num">{m.percent_complete !== null ? `${Math.round(m.percent_complete)}%` : '—'}</td>
                <td>{m.due_on?.slice(0, 10) ?? '—'}</td>
                <td>
                  {#if m.at_risk}<span class="state err">{m.projected_completion ?? 'at risk'}</span>
                  {:else}{m.projected_completion ?? '—'}{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>
</section>

<style>
  h3 {
    font-size: 0.8rem;
    margin: 1.2rem 0 0.5rem;
  }
  h3:first-child {
    margin-top: 0;
  }
  .times {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 1rem;
  }
  .times strong,
  .times span {
    display: block;
  }
  .bar {
    display: grid;
    grid-template-columns: 7.5rem 1fr 2.2rem;
    gap: 0.8rem;
    align-items: center;
    font-size: 0.83rem;
    padding: 0.2rem 0;
  }
  .bar .num {
    text-align: right;
  }
  .fill {
    display: block;
    height: 10px;
    background: var(--chart);
    border-radius: 0 4px 4px 0;
  }
  .scroll-x {
    overflow-x: auto;
    white-space: nowrap;
  }
</style>
