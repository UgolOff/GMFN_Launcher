const API = 'https://api.modrinth.com/v2';
export const PAGE_SIZE = 20;

type Target = { versionId?: string; loader?: string };

export type ContentKind = 'mod' | 'shader' | 'resourcepack';
export type CatalogKind = ContentKind | 'modpack';
export type Sort = 'relevance' | 'downloads' | 'updated';

export type ModProject = {
  project_id: string;
  slug: string;
  title: string;
  author: string;
  description: string;
  icon_url: string | null;
  downloads: number;
  display_categories: string[];
};

type Dependency = {
  project_id: string | null;
  version_id: string | null;
  file_name: string | null;
  dependency_type: string;
};

type VersionRef = { id: string; project_id: string; version_number: string };
export type ModVersion = VersionRef & {
  date_published: string;
  version_type: string;
  dependencies: Dependency[];
};

type SearchPage = { hits: ModProject[]; total_hits: number };
type ProjectRef = { id: string; title: string; icon_url: string | null };
export type ProjectImage = { url: string; title?: string | null; description?: string | null };

async function readModrinth<T>(path: string, params: Record<string, string>, signal: AbortSignal): Promise<T> {
  const response = await fetch(`${API}/${path}?${new URLSearchParams(params)}`, {
    credentials: 'omit',
    referrerPolicy: 'no-referrer',
    signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
  });
  if (!response.ok) throw new Error(`Modrinth: HTTP ${response.status}`);
  return response.json();
}

export function searchProjects(target: Target, kind: CatalogKind, query: string, categories: string[][], sort: Sort, offset: number, signal: AbortSignal) {
  const facets = [[`project_type:${kind}`]];
  if (target.versionId) facets.push([`versions:${target.versionId}`]);
  if (kind === 'mod' && target.loader) {
    facets.push([`categories:${target.loader}`], ['client_side:required', 'client_side:optional']);
  }
  for (const group of categories) facets.push(group.map(category => `categories:${category}`));
  return readModrinth<SearchPage>('search', {
    query,
    facets: JSON.stringify(facets),
    index: sort,
    limit: String(PAGE_SIZE),
    offset: String(offset),
  }, signal);
}

export function loadProjectPage(projectId: string, signal: AbortSignal) {
  return readModrinth<{ body: string; gallery?: ProjectImage[]; slug: string }>(
    `project/${encodeURIComponent(projectId)}`, {}, signal,
  );
}

export async function loadProjectVersions(target: Target, kind: CatalogKind, projectId: string, signal: AbortSignal) {
  const params: Record<string, string> = {};
  if (target.versionId) params.game_versions = JSON.stringify([target.versionId]);
  if (kind === 'mod' && target.loader) params.loaders = JSON.stringify([target.loader]);
  type FileVersion = ModVersion & { game_versions: string[]; loaders: string[]; files: { filename: string }[] };
  const versions = await readModrinth<FileVersion[]>(`project/${encodeURIComponent(projectId)}/version`, params, signal);
  const extension = kind === 'mod' ? '.jar' : kind === 'modpack' ? '.mrpack' : '.zip';
  return versions.filter(v => v.project_id === projectId && (!target.versionId || v.game_versions.includes(target.versionId))
    && (kind !== 'mod' || !target.loader || v.loaders.includes(target.loader))
    && v.files.some(f => f.filename.toLowerCase().endsWith(extension)))
    .sort((a, b) => Number(b.version_type === 'release') - Number(a.version_type === 'release')
      || Date.parse(b.date_published) - Date.parse(a.date_published));
}

export async function loadDependencyNames(dependencies: Dependency[], signal: AbortSignal) {
  const pins = [...new Set(dependencies.flatMap(({ version_id }) => version_id ? [version_id] : []))];
  const versions = pins.length ? await readModrinth<VersionRef[]>('versions', { ids: JSON.stringify(pins) }, signal) : [];
  const versionsById = new Map(versions.map(version => [version.id, version]));
  const projectFor = (dependency: Dependency) => dependency.project_id ?? versionsById.get(dependency.version_id ?? '')?.project_id;
  const ids = [...new Set(dependencies.map(projectFor).filter((id) => !!id))];
  const projects = ids.length ? await readModrinth<ProjectRef[]>('projects', { ids: JSON.stringify(ids) }, signal) : [];
  const projectsById = new Map(projects.map(project => [project.id, project]));
  return dependencies.map((dependency) => ({
    project: projectsById.get(projectFor(dependency) ?? ''),
    version: versionsById.get(dependency.version_id ?? '')?.version_number,
  }));
}
