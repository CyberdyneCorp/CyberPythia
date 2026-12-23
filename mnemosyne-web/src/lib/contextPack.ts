/** A context pack as Markdown, to paste into an agent. */
import type { ContextPack } from '$lib/models';

export function packAsMarkdown(pack: ContextPack, repository: string): string {
  const section = (title: string, lines: string[]) =>
    lines.length ? `\n## ${title}\n\n${lines.map((l) => `- ${l}`).join('\n')}\n` : '';
  const numbered = (items: { number: number; title: string; state: string }[]) =>
    items.map((i) => `#${i.number} ${i.title} (${i.state})`);
  return [
    `# ${pack.query}\n\nRepository: ${repository}\n\n${pack.repository_summary}\n`,
    section('Risks', pack.risks),
    section('Files', pack.relevant_files.map((f) => `\`${f.path}\``)),
    section('Docs', pack.relevant_docs.map((d) => `\`${d.path}\` ${d.title}`)),
    section('OpenSpec changes', pack.relevant_openspec_changes.map((c) => `${c.change_id} (${c.status})`)),
    section('Issues', numbered(pack.relevant_issues)),
    section('Pull requests', numbered(pack.relevant_pull_requests)),
    section('Next steps', pack.suggested_next_steps)
  ].join('');
}
