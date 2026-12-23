/** The content of one folder, from a flat list of paths. */
import type { SourceFile } from '$lib/models';

export interface Folder {
  folders: { name: string; path: string; files: number }[];
  files: SourceFile[];
}

export function folderAt(files: SourceFile[], path: string): Folder {
  const prefix = path ? `${path}/` : '';
  const counts = new Map<string, number>();
  const direct: SourceFile[] = [];
  for (const file of files) {
    if (!file.path.startsWith(prefix)) continue;
    const rest = file.path.slice(prefix.length);
    const slash = rest.indexOf('/');
    if (slash === -1) direct.push(file);
    else counts.set(rest.slice(0, slash), (counts.get(rest.slice(0, slash)) ?? 0) + 1);
  }
  const folders = [...counts]
    .map(([name, count]) => ({ name, path: prefix + name, files: count }))
    .sort((a, b) => a.name.localeCompare(b.name));
  return { folders, files: direct.sort((a, b) => a.path.localeCompare(b.path)) };
}
