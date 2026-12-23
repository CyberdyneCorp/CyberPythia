<script lang="ts">
  import type { IntelligenceApi } from '$lib/api/mnemosyneApi';
  import DeliveryPanel from '$lib/components/DeliveryPanel.svelte';
  import HealthPanel from '$lib/components/HealthPanel.svelte';
  import { duration, repoUrl } from '$lib/format';
  import { renderMarkdown } from '$lib/markdown';
  import type { RepositoryDetailViewModel } from '$lib/viewmodels/RepositoryDetailViewModel.svelte';

  let { vm, api }: { vm: RepositoryDetailViewModel; api: IntelligenceApi } = $props();
  const cap = $derived(vm.capabilities);
  const pulls = $derived(vm.metrics?.pr_metrics);
  const stale = $derived(
    [vm.metrics?.issue_metrics.stale_issues, pulls?.stale_prs]
      .map((list) => (Array.isArray(list) ? list.length : 0))
      .reduce((a, b) => a + b)
  );
</script>

{#if cap}
  <div class="kpis">
    <a class="kpi" href={repoUrl(vm.repoId, 'issues')}><strong>{cap.issues.open}</strong><span>open issues, {cap.issues.bugs} bugs</span></a>
    <a class="kpi" href={repoUrl(vm.repoId, 'pull-requests')}><strong>{cap.pull_requests.open}</strong><span>open pull requests</span></a>
    <div class="kpi"><strong>{duration(pulls?.avg_time_to_merge_seconds)}</strong><span>average time to merge</span></div>
    <div class="kpi"><strong>{duration(pulls?.avg_time_to_first_review_seconds)}</strong><span>average time to first review</span></div>
    <div class="kpi"><strong>{typeof pulls?.merge_rate === 'number' ? `${Math.round(pulls.merge_rate * 100)}%` : '—'}</strong><span>merge rate</span></div>
    <div class="kpi"><strong>{stale}</strong><span>without activity for long</span></div>
    <a class="kpi" href={repoUrl(vm.repoId, 'documentation')}><strong>{cap.documents}</strong><span>docs</span></a>
  </div>
{/if}

<div class="columns">
  <div>
    <HealthPanel {api} repoId={vm.repoId} />
    <section class="panel">
      <header>
        <h2>What it does</h2>
        <span class="grow"></span>
        <button class="secondary" disabled={vm.featureDocBusy} onclick={() => vm.generateFeatureDoc()}>
          {vm.featureDocBusy ? 'Writing…' : vm.featureDoc ? 'Write again' : 'Write a summary'}
        </button>
      </header>
      <div class="body">
        {#if vm.featureDoc}
          {#if !vm.featureDoc.grounded}<p class="small muted">Little is indexed, so this may be incomplete.</p>{/if}
          <!-- eslint-disable-next-line svelte/no-at-html-tags — sanitized with DOMPurify -->
          <article class="prose feature-doc">{@html renderMarkdown(vm.featureDoc.document)}</article>
        {:else if cap}
          {#if cap.capabilities.length}
            <h3>Capabilities from OpenSpec</h3>
            <div class="chips">{#each cap.capabilities as c (c)}<span class="chip">{c}</span>{/each}</div>
          {/if}
          {#if cap.documentation_topics.length}
            <h3>Documented topics</h3>
            <div class="chips">{#each cap.documentation_topics as t, i (i)}<span class="chip">{t}</span>{/each}</div>
          {/if}
          {#if !cap.capabilities.length && !cap.documentation_topics.length}
            <p class="muted">No docs or OpenSpec capabilities are indexed.</p>
          {/if}
        {/if}
      </div>
    </section>
  </div>
  <div><DeliveryPanel {api} repoId={vm.repoId} /></div>
</div>

<style>
  a.kpi {
    color: inherit;
  }
  a.kpi:hover {
    background: var(--panel2);
  }
  h3 {
    font-size: 0.8rem;
    margin: 1rem 0 0.5rem;
  }
  h3:first-child {
    margin-top: 0;
  }
</style>
