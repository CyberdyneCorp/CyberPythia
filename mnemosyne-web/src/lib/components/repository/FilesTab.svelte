<script lang="ts">
  import { page } from '$app/state';
  import MoreEntries from '$lib/components/MoreEntries.svelte';
  import { folderAt } from '$lib/folder';
  import { fileSize, githubUrl, repoUrl } from '$lib/format';
  import type { SourceFile } from '$lib/models';
  import type { RepositoryDetailViewModel } from '$lib/viewmodels/RepositoryDetailViewModel.svelte';

  let { vm, fullName }: { vm: RepositoryDetailViewModel; fullName: string } = $props();
  const FOUND = 200;
  let filter = $state('');

  const needle = $derived(filter.trim().toLowerCase());
  const path = $derived(page.url.searchParams.get('path') ?? '');
  const here = $derived(folderAt(vm.files.items, path));
  const found = $derived(needle ? vm.files.items.filter((f) => f.path.toLowerCase().includes(needle)) : []);
  const crumbs = $derived(path ? path.split('/').map((name, i, all) => ({ name, path: all.slice(0, i + 1).join('/') })) : []);
  const at = (folder: string) => repoUrl(vm.repoId, 'files', folder ? { path: folder } : {});
</script>

{#snippet row(file: SourceFile, name: string)}
  <tr>
    <td><a class="mono" href={githubUrl(fullName, file.path)} target="_blank" rel="noreferrer">{name}</a>
      {#if file.important_kind}<span class="chip">{file.important_kind.replaceAll('_', ' ')}</span>{/if}</td>
    <td class="muted wide-only">{file.language ?? ''}</td>
    <td class="muted num size">{fileSize(file.size_bytes)}</td>
  </tr>
{/snippet}

{#if !vm.files.items.length && !vm.files.loading}
  <div class="panel empty">
    The file list of this repository is not indexed. It needs <strong>Project + file list</strong> or more
    as “Indexed content” in the <a href="/">repository list</a>.
  </div>
{:else}
  <div class="toolbar">
    <input class="search" type="search" aria-label="Find a file" placeholder={`Find in ${vm.files.items.length} files`} bind:value={filter} />
    {#if !needle}
      <nav class="mono small" aria-label="Folder">
        <a href={at('')}>{fullName.split('/')[1]}</a>{#each crumbs as c (c.path)}<span class="subtle"> / </span><a href={at(c.path)}>{c.name}</a>{/each}
      </nav>
    {/if}
  </div>
  <div class="panel">
    <table>
      <tbody>
        {#if needle}
          {#each found.slice(0, FOUND) as file (file.path)}{@render row(file, file.path)}{/each}
        {:else}
          {#each here.folders as folder (folder.path)}
            <tr>
              <td><a class="mono folder" href={at(folder.path)} data-sveltekit-noscroll>{folder.name}/</a></td>
              <td class="wide-only"></td>
              <td class="muted num size">{folder.files} {folder.files === 1 ? 'file' : 'files'}</td>
            </tr>
          {/each}
          {#each here.files as file (file.path)}{@render row(file, file.path.slice(path ? path.length + 1 : 0))}{/each}
        {/if}
      </tbody>
    </table>
    {#if needle && !found.length}<p class="empty">No file matches.</p>{/if}
    {#if found.length > FOUND}<p class="empty">Showing {FOUND} of {found.length}. Type more to narrow it down.</p>{/if}
    <MoreEntries list={vm.files} />
  </div>
{/if}

<style>
  td a {
    color: var(--tx);
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }
  td a:hover {
    color: var(--ac);
  }
  .folder {
    font-weight: 600;
  }
  .size {
    text-align: right;
    white-space: nowrap;
  }
</style>
