<script lang="ts">
  /** What only makes sense for one organization. */
  import { repoUrl } from '$lib/format';
  import type { IntelligenceViewModel } from '$lib/viewmodels/IntelligenceViewModel.svelte';

  let { vm }: { vm: IntelligenceViewModel } = $props();
  const GATES = ['DONE', 'READY', 'MVP'] as const;
  const words = (list: string[]) => list.join(', ').replaceAll('_', ' ');
</script>

{#if vm.regressions?.regressions.length}
  <section class="panel">
    <header><h2>Fell back a stage</h2></header>
    <div class="scroll-x"><table><tbody>
      {#each vm.regressions.regressions as r (r.repository_id)}
        <tr><td><a href={repoUrl(r.repository_id)}>{r.full_name}</a></td><td><span class="state err">from {r.from_gate} to {r.to_gate}</span></td><td class="muted">{r.date}</td></tr>
      {/each}
    </tbody></table></div>
  </section>
{/if}

<div class="columns">
  {#if vm.readiness}
    {@const rd = vm.readiness}
    <section class="panel">
      <header>
        <h2>Readiness</h2><span class="grow"></span>
        {#each GATES as gate (gate)}<span class="small muted"><strong class="num">{rd.distribution[gate]}</strong> {gate}</span>{/each}
      </header>
      <ul class="scroll-y">
        {#each rd.repositories as r (r.repository_id)}
          {@const missing = r.gate === 'MVP' ? r.missing_for_ready : r.gate === 'READY' ? r.missing_for_done : []}
          <li>
            <a href={repoUrl(r.repository_id)}>{r.full_name}</a> <span class="chip">{r.gate}</span>
            {#if missing.length}<div class="small subtle">Missing for {r.gate === 'MVP' ? 'READY' : 'DONE'}: {words(missing)}</div>{/if}
          </li>
        {:else}<li class="muted">No repositories.</li>{/each}
      </ul>
    </section>
  {/if}

  {#if vm.vulnerabilities}
    {@const vn = vm.vulnerabilities}
    <section class="panel">
      <header>
        <h2>Vulnerabilities</h2><span class="grow"></span>
        <span class="small muted"><strong class="num">{vn.total_critical}</strong> critical</span>
        <span class="small muted"><strong class="num">{vn.total_high}</strong> high</span>
      </header>
      <ul class="scroll-y">
        {#each vn.repositories as r (r.repository_id)}
          <li class="split"><a href={repoUrl(r.repository_id)}>{r.full_name}</a><span class="state err">{r.critical} critical, {r.high} high</span></li>
        {:else}<li class="muted">No critical or high alerts. This needs a GitHub App that may read Dependabot alerts.</li>{/each}
      </ul>
    </section>
  {/if}

  {#if vm.openspec}
    {@const cov = vm.openspec}
    <section class="panel">
      <header><h2>OpenSpec coverage</h2><span class="grow"></span><span class="small muted">{cov.with_openspec.length} of {cov.total} repositories</span></header>
      <ul class="scroll-y">
        {#each cov.with_openspec as r (r.repository_id)}
          <li class="split"><a href={repoUrl(r.repository_id, 'openspec')}>{r.full_name}</a><span class="state ok">{r.openspec_changes} changes</span></li>
        {/each}
        {#each cov.without_openspec as r (r.repository_id)}
          <li class="split"><a href={repoUrl(r.repository_id)}>{r.full_name}</a><span class="state">none</span></li>
        {/each}
      </ul>
    </section>
  {/if}

  {#if vm.capabilities}
    <section class="panel">
      <header><h2>Capabilities</h2><span class="grow"></span><span class="small muted">{vm.capabilities.capabilities.length} in {vm.capabilities.repositories} repositories, {vm.capabilities.total_open_bugs} open bugs</span></header>
      <div class="body chips scroll-y">
        {#each vm.capabilities.capabilities as c (c)}<span class="chip">{c}</span>{:else}<span class="muted">No OpenSpec capabilities are indexed.</span>{/each}
      </div>
    </section>
  {/if}
</div>

<style>
  ul {
    list-style: none;
    margin: 0;
    padding: 0.3rem 0;
    max-height: 20rem;
  }
  li {
    padding: 0.4rem 1rem;
  }
  .split {
    display: flex;
    justify-content: space-between;
    gap: 1rem;
  }
  li a,
  td a {
    color: var(--tx);
  }
</style>
