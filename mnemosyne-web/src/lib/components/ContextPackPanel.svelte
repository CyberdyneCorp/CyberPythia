<script lang="ts">
  import { packAsMarkdown } from '$lib/contextPack';
  import { githubUrl, modeLabel, repoUrl } from '$lib/format';
  import type { ContextPack } from '$lib/models';

  let { pack, repoId, fullName }: { pack: ContextPack; repoId: string; fullName: string } = $props();
  let copied = $state(false);

  interface Entry {
    text: string;
    href?: string;
    note?: string;
  }
  const github = $derived(githubUrl(fullName));
  const sections = $derived<{ title: string; entries: Entry[] }[]>([
    { title: 'Risks', entries: pack.risks.map((text) => ({ text })) },
    { title: 'Files', entries: pack.relevant_files.map((f) => ({ text: f.path, href: githubUrl(fullName, f.path) })) },
    { title: 'Docs', entries: pack.relevant_docs.map((d) => ({ text: d.title || d.path, href: repoUrl(repoId, 'documentation', { doc: d.path }), note: d.path })) },
    { title: 'OpenSpec changes', entries: pack.relevant_openspec_changes.map((c) => ({ text: c.change_id, href: repoUrl(repoId, 'openspec'), note: c.status })) },
    { title: 'Issues', entries: pack.relevant_issues.map((i) => ({ text: `#${i.number} ${i.title}`, href: `${github}/issues/${i.number}`, note: i.state })) },
    { title: 'Pull requests', entries: pack.relevant_pull_requests.map((p) => ({ text: `#${p.number} ${p.title}`, href: `${github}/pull/${p.number}`, note: p.state })) },
    { title: 'Next steps', entries: pack.suggested_next_steps.map((text) => ({ text })) }
  ]);

  async function copy() {
    await navigator.clipboard.writeText(packAsMarkdown(pack, fullName));
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }
</script>

<section class="panel">
  <header>
    <h2>{pack.query}</h2>
    <span class="grow"></span>
    <button class="secondary" onclick={copy}>{copied ? 'Copied' : 'Copy for an agent'}</button>
  </header>
  <div class="body">
    <p class="muted">{pack.repository_summary}</p>
    {#each sections.filter((s) => s.entries.length) as section (section.title)}
      <h3>{section.title}</h3>
      <ul>
        {#each section.entries as entry, i (i)}
          <li>
            {#if entry.href}<a href={entry.href} target={entry.href.startsWith('http') ? '_blank' : undefined} rel="noreferrer">{entry.text}</a>
            {:else}{entry.text}{/if}
            {#if entry.note}<span class="subtle small">{entry.note}</span>{/if}
          </li>
        {/each}
      </ul>
    {/each}
    {#if pack.excluded_categories.length}
      <p class="small muted">Not included, because only “{modeLabel(pack.mode)}” is indexed: {pack.excluded_categories.join(', ').replaceAll('_', ' ')}.</p>
    {/if}
  </div>
</section>

<style>
  p {
    margin: 0;
  }
  h3 {
    font-size: 0.82rem;
    margin: 1.2rem 0 0.3rem;
  }
  ul {
    margin: 0 0 1rem;
    padding-left: 1.2rem;
    line-height: 1.75;
  }
</style>
