import { PAGE_SIZE, type ModProject, type ModVersion, type Sort } from './modrinth';

function demoVersion(version: string, date: string, dependencies: ModVersion['dependencies'] = [], type = 'release') {
  return { id: version, version_number: version, date_published: date, dependencies, version_type: type };
}

function requires(project: string, version: string | null = null) {
  return { project_id: project, version_id: version, file_name: null, dependency_type: 'required' };
}

// shortcut: These samples are for browser preview; the desktop CurseForge client requires an API key.
const projects = [
  {
    slug: 'fabric-api', title: 'Fabric API', author: 'modmuss50', downloads: 169_000_000,
    description: 'Базовая библиотека Fabric. Добавляет общие интерфейсы и события, которые используют другие моды.',
    icon_url: 'https://cdn.modrinth.com/data/P7dR8mSH/icon.png', display_categories: ['library'],
    versions: [demoVersion('0.119.4+1.21.4', '2025-04-29'), demoVersion('0.119.3+1.21.4', '2025-04-16')],
  },
  {
    slug: 'jade', title: 'Jade', author: 'Snownee', downloads: 147_000_000,
    description: 'Подсказки о блоках, мобах и содержимом контейнеров прямо под прицелом.',
    icon_url: 'https://media.forgecdn.net/avatars/thumbnails/207/323/256/256/636965628804677340.png', display_categories: ['utility'],
    versions: [demoVersion('17.2.2+fabric', '2025-08-07', [], 'beta'), demoVersion('17.2.1+fabric', '2025-04-06', [], 'beta')],
  },
  {
    slug: 'journeymap', title: 'JourneyMap', author: 'techbrew', downloads: 117_000_000,
    description: 'Мини-карта и карта мира с путевыми точками. Открывает местность по мере исследования.',
    icon_url: 'https://cdn.modrinth.com/data/lfHFW1mp/a1c571a21a88f6fa59eab67829f216f65ab393ee_96.webp',
    display_categories: ['adventure', 'utility'],
    versions: [demoVersion('1.21.4-6.0.0-beta.47+fabric', '2025-07-20', [], 'beta')],
  },
  {
    slug: 'cloth-config', title: 'Cloth Config API', author: 'shedaniel', downloads: 104_000_000,
    description: 'Библиотека для экранов настроек других модов.',
    icon_url: 'https://media.forgecdn.net/avatars/thumbnails/282/467/256/256/637289313020452406.png', display_categories: ['library'],
    versions: [demoVersion('17.0.144+fabric', '2025-03-03')],
  },
  {
    slug: 'appleskin', title: 'AppleSkin', author: 'squeek502', downloads: 95_000_000,
    description: 'Показывает сытость и питательность еды в инвентаре и на игровой панели.',
    icon_url: 'https://cdn.modrinth.com/data/EsAfCjCV/icon.png', display_categories: ['food', 'utility'],
    versions: [demoVersion('3.0.6+mc1.21.3', '2024-12-03', [requires('fabric-api')])],
  },
  {
    slug: 'mouse-tweaks', title: 'Mouse Tweaks', author: 'YaLTeR', downloads: 82_000_000,
    description: 'Удобное перетаскивание и прокрутка стопок предметов в инвентаре.',
    icon_url: 'https://cdn.modrinth.com/data/aC3cM3Vq/6c0eaa4e60a9c87f4766f222ff63286f09da32c0_96.webp',
    display_categories: ['storage', 'utility'],
    versions: [demoVersion('1.21.3-2.27-fabric', '2024-12-04', [requires('fabric-api')])],
  },
  {
    slug: 'sodium', title: 'Sodium', author: 'CaffeineMC', downloads: 47_000_000,
    description: 'Заменяет рендерер Minecraft, повышает FPS и уменьшает подтормаживания.',
    icon_url: 'https://cdn.modrinth.com/data/AANobbMI/295862f4724dc3f78df3447ad6072b2dcd3ef0c9_96.webp', display_categories: ['optimization'],
    versions: [demoVersion('mc1.21.4-0.6.13-fabric', '2025-05-17'), demoVersion('mc1.21.4-0.6.9-fabric', '2025-02-15')],
  },
  {
    slug: 'iris', title: 'Iris Shaders', author: 'coderbot', downloads: 31_000_000,
    description: 'Добавляет поддержку шейдеров и работает вместе с Sodium.',
    icon_url: 'https://cdn.modrinth.com/data/YL57xq9U/18d0e7f076d3d6ed5bedd472b853909aac5da202_96.webp',
    display_categories: ['optimization', 'decoration'],
    versions: [
      demoVersion('1.8.8+1.21.4-fabric', '2025-02-27', [requires('sodium')]),
      demoVersion('1.8.7+1.21.4-fabric', '2025-02-15', [requires('sodium', 'mc1.21.4-0.6.9-fabric')]),
    ],
  },
].map(project => ({ ...project, project_id: project.slug }));

export function searchCurseForge(query: string, categories: string[], sort: Sort, offset: number) {
  const text = query.toLowerCase();
  const found = projects.filter(project =>
    `${project.title} ${project.author} ${project.description}`.toLowerCase().includes(text)
    && (!categories.length || categories.some(category => project.display_categories.includes(category))),
  );
  if (sort === 'updated') found.sort((a, b) => b.versions[0].date_published.localeCompare(a.versions[0].date_published));
  else found.sort((a, b) => {
    if (sort === 'relevance' && text) {
      const startsWithQuery = (project: ModProject) => Number(project.title.toLowerCase().startsWith(text));
      const titleMatch = startsWithQuery(b) - startsWithQuery(a);
      if (titleMatch) return titleMatch;
    }
    return b.downloads - a.downloads;
  });
  return { hits: found.slice(offset, offset + PAGE_SIZE), total_hits: found.length };
}

export function curseForgeVersions(projectId: string): ModVersion[] {
  return projects.find(project => project.project_id === projectId)?.versions.map(version => ({ ...version, project_id: projectId })) ?? [];
}

export function curseForgeDependencyNames(dependencies: ModVersion['dependencies']) {
  return dependencies.map(dependency => ({
    project: projects.find(project => project.project_id === dependency.project_id),
    version: dependency.version_id ?? undefined,
  }));
}
