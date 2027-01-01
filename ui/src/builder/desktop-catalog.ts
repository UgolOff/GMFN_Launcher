import { invoke } from '@tauri-apps/api/core';
import type { PlayInstance } from '../play-screen';
import { kinds } from './settings';
import { loadProjectVersions, searchProjects, type CatalogKind, type ModProject, type ModVersion, type Sort } from './modrinth';

export type Source = 'modrinth' | 'curseforge';
export type Project = ModProject & { updated?: string; websiteOnly?: boolean };
export type Release = { id: string; name: string; date?: string; games?: string[]; dependencies: ModVersion['dependencies'] };
export type Category = { id: string; name: string; children?: Category[] };
export type Groups = Record<string, Category[]>;
export const titles = { mod: 'Моды', shader: 'Шейдеры', resourcepack: 'Ресурспаки', modpack: 'Готовые сборки' };
export const sources = { modrinth: 'Modrinth', curseforge: 'CurseForge' };
const cfPaths = { mod: 'mc-mods', shader: 'shaders', resourcepack: 'texture-packs', modpack: 'modpacks' };
export function projectUrl(source: Source, kind: CatalogKind, slug?: string) {
  const section = source === 'modrinth' ? `https://modrinth.com/${kind}` : `https://www.curseforge.com/minecraft/${cfPaths[kind]}`;
  return slug ? `${section}/${encodeURIComponent(slug)}` : section;
}

export async function categoryGroups(id: string, source: Source, kind: CatalogKind): Promise<Groups> {
  if (source === 'modrinth') {
    const groups = kind === 'modpack' ? { Категории: { adventure: 'Приключения', challenging: 'Сложные', combat: 'Сражения', 'kitchen-sink': 'Всё сразу', lightweight: 'Лёгкие', magic: 'Магия', multiplayer: 'Мультиплеер', optimization: 'Оптимизация', quests: 'Квесты', technology: 'Технологии' } } : kinds[kind].groups;
    return Object.fromEntries(Object.entries(groups).map(([group, labels]) => [group, Object.entries(labels).map(([id, name]) => ({ id, name }))]));
  }
  type Item = { id: number; name: string; parentCategoryId: number; isClass: boolean; displayIndex: number };
  const { data } = await invoke<{ data: Item[] }>('curse_categories', { id, kind: kind === 'modpack' ? null : kind });
  const categories = data.filter(c => !c.isClass).sort((a, b) => a.displayIndex - b.displayIndex || a.name.localeCompare(b.name, 'ru'));
  const indexed = new Map(categories.map(c => [c.id, { id: String(c.id), name: c.name, children: [] as Category[] }]));
  const roots: Category[] = [];
  for (const c of categories) {
    const parent = c.id === c.parentCategoryId ? undefined : indexed.get(c.parentCategoryId);
    (parent?.children ?? roots).push(indexed.get(c.id)!);
  }
  return { Категории: roots };
}

export async function projects(instance: PlayInstance, source: Source, kind: CatalogKind, query: string, filters: string[][], sort: string, offset: number, gameVersion: string, signal: AbortSignal): Promise<{ hits: Project[]; total_hits: number }> {
  if (source === 'modrinth') {
    return searchProjects({ versionId: gameVersion || undefined, loader: instance.loader?.kind }, kind, query, filters, sort as Sort, offset, signal);
  }
  type Hit = { id: number; slug: string; name: string; summary: string; authors: { name: string }[]; logo?: { thumbnailUrl?: string; url?: string } | null; downloadCount: number; dateModified: string; categories: { name: string }[] };
  const page = await invoke<{ data: (Hit & { allowModDistribution?: boolean | null })[]; pagination: { totalCount: number } }>('browse_curseforge', { id: instance.id, options: {
    kind: kind === 'modpack' ? null : kind, query, offset, sort, categories: filters.flat().map(Number), gameVersion: gameVersion || null,
  } });
  return { total_hits: Math.min(page.pagination.totalCount, 10_000), hits: page.data.map(p => ({ project_id: String(p.id), slug: p.slug, title: p.name, description: p.summary,
    websiteOnly: p.allowModDistribution === false,
    author: (p.authors ?? []).map(a => a.name).join(', '), icon_url: p.logo?.thumbnailUrl || p.logo?.url || null, downloads: p.downloadCount, display_categories: (p.categories ?? []).map(c => c.name), updated: p.dateModified })) };
}

export async function releases(instance: PlayInstance, source: Source, kind: CatalogKind, project: string, gameVersion: string, signal: AbortSignal): Promise<Release[]> {
  if (source === 'modrinth') {
    const versions = await loadProjectVersions({ versionId: gameVersion || undefined, loader: instance.loader?.kind }, kind, project, signal);
    return versions.map(v => ({ id: v.id, name: v.version_number, date: v.date_published, games: v.game_versions, dependencies: v.dependencies }));
  }
  const result: Release[] = [];
  let offset: number | null = 0;
  do {
    signal.throwIfAborted();
    if (kind === 'modpack') {
      type File = { id: number; displayName: string; fileName: string; isAvailable: boolean; isServerPack?: boolean; gameVersions: string[]; fileDate: string };
      const page: { data: File[]; pagination: { totalCount: number } } = await invoke('curse_pack_versions', { id: instance.id, project: Number(project), offset, gameVersion: gameVersion || null });
      for (const f of page.data) if (f.isAvailable && !f.isServerPack) result.push({ id: String(f.id), name: f.displayName || f.fileName, games: f.gameVersions, date: f.fileDate, dependencies: [] });
      offset += page.data.length;
      if (!page.data.length || offset >= Math.min(10_000, page.pagination.totalCount)) offset = null;
    } else {
      type Version = { versionId: string; displayName: string; fileName: string; dependencies: { modId: number; relationType: number }[] };
      const page: { versions: Version[]; nextOffset: number | null } = await invoke('curseforge_versions', { id: instance.id, kind, project, offset: kind === 'mod' ? null : offset });
      signal.throwIfAborted();
      for (const v of page.versions) result.push({ id: v.versionId, name: v.displayName || v.fileName, dependencies: v.dependencies.map(d => ({ project_id: String(d.modId), version_id: null, file_name: null, dependency_type: d.relationType === 3 ? 'required' : d.relationType === 2 ? 'optional' : 'related' })) });
      offset = page.nextOffset;
    }
  } while (offset !== null);
  return result;
}
