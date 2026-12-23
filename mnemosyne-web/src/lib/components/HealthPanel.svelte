<script lang="ts">
  import type { IntelligenceApi } from '$lib/api/mnemosyneApi';
  import { gradeClass } from '$lib/format';
  import { RepositoryHealthViewModel } from '$lib/viewmodels/IntelligenceViewModel.svelte';

  let { api, repoId }: { api: IntelligenceApi; repoId: string } = $props();
  const vm = new RepositoryHealthViewModel(api, repoId);

  $effect(() => {
    void vm.load();
  });

  const NAMES: Record<string, string> = { testing_ci: 'tests and CI' };

  function level(score: number | null): string {
    if (score === null) return 'none';
    if (score >= 75) return 'good';
    return score >= 50 ? 'fair' : 'poor';
  }
</script>

<section class="panel">
  <header>
    <h2>Health</h2>
    <span class="grow"></span>
    {#if vm.health?.has_data}
      <strong class="num">{Math.round(vm.health.overall ?? 0)}</strong><span class="subtle small">of 100</span>
      <span class="grade-chip {gradeClass(vm.health.grade)}">{vm.health.grade}</span>
    {/if}
  </header>
  <div class="body">
    {#if vm.error}<p class="error">{vm.error}</p>{/if}
    {#if vm.busy && !vm.health}<p class="muted">Loading…</p>{/if}
    {#if vm.health && !vm.health.has_data}
      <p class="muted">No score yet. It appears after the first sync.</p>
    {/if}
    {#if vm.health?.has_data}
      {#each vm.health.components as c (c.name)}
        <div class="part">
          <span class="muted">{NAMES[c.name] ?? c.name.replaceAll('_', ' ')}</span>
          <span class="track"><span class="fill {level(c.score)}" style:width={`${c.score ?? 0}%`}></span></span>
          <span class="num">{c.score === null ? 'n/a' : Math.round(c.score)}</span>
        </div>
      {/each}
      {#each vm.health.findings as f, i (i)}
        <p class="finding">
          <span class="state {f.severity === 'critical' ? 'err' : f.severity === 'warning' ? 'warn' : ''}">{f.severity}</span>
          {f.message}
        </p>
      {/each}
    {/if}
  </div>
</section>

<style>
  .part {
    display: grid;
    grid-template-columns: 7.5rem 1fr 2.2rem;
    gap: 0.8rem;
    align-items: center;
    font-size: 0.83rem;
    padding: 0.28rem 0;
  }
  .part .num {
    text-align: right;
  }
  .track {
    height: 6px;
    border-radius: 3px;
    background: var(--line);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    border-radius: 3px;
  }
  .fill.good {
    background: var(--green);
  }
  .fill.fair {
    background: var(--ac);
  }
  .fill.poor {
    background: var(--red);
  }
  .finding {
    display: flex;
    gap: 0.7rem;
    margin: 0.8rem 0 0;
    font-size: 0.83rem;
  }
</style>
