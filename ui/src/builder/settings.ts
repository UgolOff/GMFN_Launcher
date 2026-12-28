import { mountInstalledContent, type FileActions } from '../content';
import { versionLabel, type PlayInstance, type PlayState } from '../play-screen';
import { curseForgeDependencyNames, curseForgeVersions, searchCurseForge } from './curseforge';
import { loadDependencyNames, loadProjectPage, loadProjectVersions, searchProjects, type ContentKind, type ModProject, type ModVersion, type Sort } from './modrinth';
import { showProjectPage } from './project-page';
import markup from './settings.html?raw';
import './settings.css';

export const kinds: Record<ContentKind, { title: string; item: string; groups: Record<string, Record<string, string>> }> = {
  mod: { title: 'Моды', item: 'Мод', groups: {
    Категории: {
      optimization: 'Оптимизация', utility: 'Удобство', library: 'Библиотеки', adventure: 'Приключения',
      decoration: 'Декор', technology: 'Технологии', magic: 'Магия', worldgen: 'Генерация мира',
      mobs: 'Мобы', equipment: 'Снаряжение', food: 'Еда', storage: 'Хранение', transportation: 'Транспорт',
      'game-mechanics': 'Игровые механики', social: 'Общение', management: 'Управление', economy: 'Экономика',
      minigame: 'Мини-игры', cursed: 'Странное',
    },
  } },
  shader: { title: 'Шейдеры', item: 'Шейдер', groups: {
    Стиль: { realistic: 'Реализм', 'semi-realistic': 'Полуреализм', 'vanilla-like': 'В стиле Vanilla', cartoon: 'Мультяшный', fantasy: 'Фэнтези' },
    Нагрузка: { potato: 'Минимальная', low: 'Низкая', medium: 'Средняя', high: 'Высокая', screenshot: 'Для скриншотов' },
    Эффекты: { atmosphere: 'Атмосфера', bloom: 'Свечение', 'colored-lighting': 'Цветной свет', reflections: 'Отражения', shadows: 'Тени', 'path-tracing': 'Трассировка лучей' },
  } },
  resourcepack: { title: 'Ресурспаки', item: 'Ресурспак', groups: {
    Стиль: { 'vanilla-like': 'В стиле Vanilla', realistic: 'Реализм', simplistic: 'Минимализм', themed: 'Тематические', combat: 'Для PvP', tweaks: 'Небольшие изменения' },
    Разрешение: { '16x': '16×', '32x': '32×', '64x': '64×', '128x': '128×', '256x': '256×', '512x+': '512× и выше' },
    Содержимое: { blocks: 'Блоки', items: 'Предметы', gui: 'Интерфейс', audio: 'Звуки', models: 'Модели', fonts: 'Шрифты' },
  } },
};
const versionTypes: Record<string, string> = { release: 'Релиз', beta: 'Бета', alpha: 'Альфа' };
const dependencyTypes: Record<string, string> = {
  required: 'Обязательная', optional: 'Необязательная', incompatible: 'Несовместима', embedded: 'Встроена',
};
const sourceNames = { modrinth: 'Modrinth', curseforge: 'CurseForge' };
const countFormat = new Intl.NumberFormat('ru');
const downloadFormat = new Intl.NumberFormat('ru', { notation: 'compact', maximumFractionDigits: 1 });

type Source = keyof typeof sourceNames;
type Selection = { project: ModProject; source: Source; kind: ContentKind };
type Draft = Map<string, Selection & { version: ModVersion; includeDependencies: boolean }>;
type Card = { row: HTMLLIElement; choice: Selection; latest?: ModVersion; versionStatus: string };
type DraftItem = { source: Source; kind: ContentKind; projectId: string; versionId: string; includeDependencies: boolean };
type DraftRequest = { instanceId: string; items: DraftItem[] };
type InstallReport = { installed: string[]; skipped: string[] };
const installResult = (prefix: string, { installed, skipped }: InstallReport) =>
  `${prefix}: ${installed.length ? installed.join(', ') : 'ничего не загружено'}.${skipped.length ? ` Не найдены зависимости: ${skipped.join(', ')}.` : ''}`;
type BuilderActions = {
  installDraft(id: string, items: DraftItem[]): Promise<InstallReport>;
  chooseMinecraft(version: string | undefined, loader: PlayInstance['loader']): void;
  files: FileActions;
};
type Section = 'general' | 'catalog' | 'draft' | 'installed';

function projectKey({ project, source, kind }: Selection) {
  return `${source}:${kind}:${project.project_id}`;
}

function setProjectLink(link: HTMLAnchorElement, { project, source, kind }: Selection) {
  link.hidden = source !== 'modrinth';
  link.href = `https://modrinth.com/${kind}/${encodeURIComponent(project.slug)}`;
  link.setAttribute('aria-label', `Страница проекта ${project.title}`);
}

function hasDownloadableDependencies(version: ModVersion) {
  return version.dependencies.some(({ dependency_type }) => dependency_type === 'required' || dependency_type === 'optional');
}

function setIcon(icon: Element, name: string, url?: string | null) {
  const image = icon.querySelector('img')!;
  image.onerror = () => { image.hidden = true; };
  icon.setAttribute('data-letter', name.trim().slice(0, 1).toUpperCase());
  if (url?.startsWith('https://cdn.modrinth.com/') || url?.startsWith('https://media.forgecdn.net/')) {
    image.src = url;
    image.hidden = false;
  } else {
    image.removeAttribute('src');
    image.hidden = true;
  }
}

export function mountInstanceSettings(settings: HTMLDialogElement, actions?: BuilderActions) {
  const memory = settings.querySelector<HTMLFormElement>('#instance-memory-form')!;
  const inherit = memory.querySelector<HTMLInputElement>('#use-default-memory')!;
  const memoryValue = memory.querySelector<HTMLInputElement>('#instance-memory')!;
  const memorySlider = memory.querySelector<HTMLInputElement>('#instance-memory-slider')!;
  let defaultMemory = memoryValue.value;
  let customMemory = defaultMemory;
  let savedMemory: number | null = null;
  const changes = memory.querySelector<HTMLElement>('#instance-memory-changes')!;
  function memoryEdited() { changes.hidden = (inherit.checked ? null : memoryValue.valueAsNumber) === savedMemory; }
  memory.addEventListener('input', memoryEdited);
  memory.addEventListener('change', memoryEdited);
  settings.classList.add('builder-settings');
  memory.remove();
  settings.insertAdjacentHTML('afterbegin', markup);

  const find = <T extends HTMLElement = HTMLElement>(id: string) => settings.querySelector<T>(`#${id}`)!;
  const general = find('builder-general');
  general.append(memory);
  function syncMemory() {
    memoryValue.disabled = memorySlider.disabled = inherit.checked;
    memoryValue.value = inherit.checked ? defaultMemory : customMemory;
    memoryValue.dispatchEvent(new Event('input'));
    memoryEdited();
  }
  function resetMemory() {
    inherit.checked = savedMemory === null;
    customMemory = savedMemory === null ? defaultMemory : String(savedMemory);
    syncMemory();
  }
  memory.querySelector<HTMLButtonElement>('#discard-instance-memory')!.onclick = resetMemory;
  inherit.onchange = () => {
    if (inherit.checked) customMemory = memoryValue.value;
    syncMemory();
  };
  const installedPanel = find('builder-installed');
  const loadInstalled = mountInstalledContent(installedPanel, find('builder-file-row'), actions?.files);
  if (!actions) {
    memory.querySelector<HTMLButtonElement>('[data-close]')!.onclick = () => settings.close();
    memory.onsubmit = (event) => {
      event.preventDefault();
      memory.querySelector('[role=status]')!.textContent = 'В предпросмотре лимит не сохраняется.';
    };
  }
  const modsPanel = find('builder-mods-panel');
  const generalTab = find<HTMLButtonElement>('builder-general-tab');
  const kindTabs = settings.querySelectorAll<HTMLButtonElement>('.builder-sections [data-kind]');
  const catalog = find('builder-catalog');
  const unavailable = find('builder-unavailable');
  const form = find<HTMLFormElement>('builder-search');
  const query = find<HTMLInputElement>('builder-query');
  const sort = find<HTMLSelectElement>('builder-sort');
  const filters = find('builder-filters');
  const reset = find<HTMLButtonElement>('builder-reset');
  const results = find('builder-mods');
  const total = find('builder-total');
  const searchStatus = find('builder-catalog-status');
  const more = find<HTMLButtonElement>('builder-more');
  const cardTemplate = find<HTMLTemplateElement>('builder-mod-card');
  const detail = find<HTMLDialogElement>('builder-version-dialog');
  const projectTitle = find('builder-project-title');
  const projectLink = find<HTMLAnchorElement>('builder-project-link');
  const versionChoice = find<HTMLSelectElement>('builder-version');
  const latest = find('builder-latest');
  const retryVersions = find<HTMLButtonElement>('builder-retry-versions');
  const dependencyList = find('builder-dependency-list');
  const dependencyCount = find('builder-dependency-count');
  const dependencyStatus = find('builder-dependency-status');
  const dependencyTemplate = find<HTMLTemplateElement>('builder-dependency-row');
  const dependencyOption = find('builder-dependency-choice');
  const includeDependencies = find<HTMLInputElement>('builder-include-dependencies');
  const add = find<HTMLButtonElement>('builder-add');
  const installButton = find<HTMLButtonElement>('builder-install');
  const installStatus = find('builder-install-status');
  const otherMinecraft = find<HTMLButtonElement>('builder-other-minecraft');
  const alternatives = find('builder-alternatives');
  const gameVersions = find<HTMLSelectElement>('builder-game-versions');
  const installedToggle = find<HTMLButtonElement>('builder-installed-toggle');
  const draftToggle = find<HTMLButtonElement>('builder-draft-toggle');
  const draftPanel = find('builder-draft');
  const draftList = find('builder-draft-list');
  const draftStatus = find('builder-draft-status');
  const draftTemplate = find<HTMLTemplateElement>('builder-draft-row');
  const installAll = find<HTMLButtonElement>('builder-install-all');
  const batchStatus = find('builder-batch-status');
  const sourceButtons = settings.querySelectorAll<HTMLButtonElement>('[data-source]');

  const drafts = new Map<string, Draft>();
  const cards = new Map<string, Card>();
  const versionCache = new Map<string, ModVersion[]>();
  const filterChoices = new Map<ContentKind, Set<string>>();
  let instance: PlayInstance;
  let draft: Draft;
  let kind: ContentKind = 'mod';
  let source: Source = 'modrinth';
  let selection: Selection | undefined;
  let versions: ModVersion[] = [];
  let searchRequest: AbortController | undefined;
  let versionRequest: AbortController | undefined;
  let dependencyRequest: AbortController | undefined;
  let searchTimer = 0;
  let offset = 0;
  let otherVersions = false;
  let started = false;
  let installing = false;
  const versionObserver = new IntersectionObserver((entries) => {
    const signal = searchRequest?.signal;
    if (!signal || signal.aborted) return;
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      const card = cards.get((entry.target as HTMLElement).dataset.projectKey!);
      versionObserver.unobserve(entry.target);
      if (card?.row === entry.target) void showLatest(card, signal);
    }
  }, { rootMargin: '96px 0px' });

  function showSection(section: Section) {
    const additions = section !== 'general';
    const supported = kind !== 'mod' || !!instance.loader;
    general.hidden = additions;
    modsPanel.hidden = !additions;
    generalTab.setAttribute('aria-pressed', String(!additions));
    generalTab.autofocus = !additions;
    for (const button of kindTabs) {
      const active = additions && button.dataset.kind === kind;
      button.setAttribute('aria-pressed', String(active));
      button.autofocus = active;
    }
    draftToggle.hidden = !additions;
    draftToggle.setAttribute('aria-pressed', String(section === 'draft'));
    installedToggle.hidden = !additions;
    installedToggle.setAttribute('aria-pressed', String(section === 'installed'));
    unavailable.hidden = section !== 'catalog' || supported;
    catalog.hidden = section !== 'catalog' || !supported;
    draftPanel.hidden = section !== 'draft';
    installedPanel.hidden = section !== 'installed';
    modsPanel.scrollTop = 0;
    if (section === 'installed') void loadInstalled(instance, kind);
    if (!catalog.hidden && !started) {
      started = true;
      void search();
    }
  }

  function updateCard(card: Card) {
    const saved = draft.get(projectKey(card.choice));
    const version = saved?.version ?? card.latest;
    const choose = card.row.querySelector<HTMLButtonElement>('[data-version]')!;
    const addToDraft = card.row.querySelector<HTMLButtonElement>('[data-add]')!;
    choose.querySelector('span')!.textContent = version?.version_number ?? card.versionStatus;
    choose.title = version ? `${saved ? 'Версия в черновике' : 'Рекомендуемая версия'}: ${version.version_number} для Minecraft ${instance.versionId}` : card.versionStatus;
    choose.setAttribute('aria-label', version ? `${card.choice.project.title}: ${choose.title}. Изменить версию` : `${card.choice.project.title}: ${choose.title}`);
    const addLabel = saved ? 'В черновике' : 'Добавить в сборку';
    addToDraft.querySelector('span')!.textContent = addLabel;
    addToDraft.setAttribute('aria-label', `${addLabel}: ${card.choice.project.title}`);
    addToDraft.disabled = !!saved || !version;
    card.row.toggleAttribute('data-saved', !!saved);
  }

  function renderCard(choice: Selection) {
    const { project, kind } = choice;
    const row = cardTemplate.content.firstElementChild!.cloneNode(true) as HTMLLIElement;
    const card: Card = { row, choice, versionStatus: 'Загрузка версии…' };
    const detailsButton = row.querySelector<HTMLButtonElement>('.builder-card-details')!;
    setIcon(row.querySelector('.builder-icon')!, project.title, project.icon_url);
    row.querySelector('strong')!.textContent = project.title;
    row.querySelector('.builder-card-author')!.textContent = project.author;
    row.querySelector('.builder-card-description')!.textContent = project.description;
    row.querySelector('.builder-downloads span')!.textContent = downloadFormat.format(project.downloads);
    setProjectLink(row.querySelector<HTMLAnchorElement>('.builder-card-link')!, choice);
    const categories = Object.assign({}, ...Object.values(kinds[kind].groups)) as Record<string, string>;
    for (const category of project.display_categories.filter((name) => Object.hasOwn(categories, name)).slice(0, 3)) {
      const tag = document.createElement('span');
      tag.className = 'builder-badge';
      tag.textContent = categories[category];
      row.querySelector('.builder-card-tags')!.append(tag);
    }
    detailsButton.setAttribute('aria-label', `О проекте ${project.title}`);
    detailsButton.onclick = () => { void showProject(choice); };
    row.querySelector<HTMLButtonElement>('[data-version]')!.onclick = () => { void showProject(choice, true); };
    row.querySelector<HTMLButtonElement>('[data-add]')!.onclick = () => {
      if (!card.latest) return;
      detailsButton.focus({ preventScroll: true });
      addToDraft(choice, card.latest, false);
    };
    const key = projectKey(choice);
    cards.set(key, card);
    row.dataset.projectKey = key;
    updateCard(card);
    results.append(row);
    versionObserver.observe(row);
  }

  function instanceTarget() {
    return { versionId: instance.versionId, loader: instance.loader?.kind };
  }

  function chooseMinecraft(version?: string) {
    if (!actions) return;
    if (detail.open) detail.close();
    settings.close();
    actions.chooseMinecraft(version, instance.loader);
  }
  otherMinecraft.onclick = () => chooseMinecraft();
  find('builder-create-compatible').hidden = !actions;
  find('builder-create-compatible').onclick = () => chooseMinecraft(gameVersions.value || undefined);

  async function loadVersions(choice: Selection, signal: AbortSignal) {
    const target = instanceTarget();
    const key = `${projectKey(choice)}:${target.versionId}:${target.loader ?? ''}`;
    const cached = versionCache.get(key);
    if (cached) return cached;
    const available = choice.source === 'modrinth'
      ? await loadProjectVersions(target, choice.kind, choice.project.project_id, signal)
      : curseForgeVersions(choice.project.project_id);
    if (!signal.aborted) versionCache.set(key, available);
    return available;
  }

  async function showLatest(card: Card, signal: AbortSignal) {
    try {
      const [latest] = await loadVersions(card.choice, signal);
      if (signal.aborted) return;
      card.latest = latest;
      card.versionStatus = `Нет для ${instance.versionId}`;
    } catch {
      if (signal.aborted) return;
      card.versionStatus = 'Версия недоступна';
    }
    updateCard(card);
  }

  async function search(append = false) {
    window.clearTimeout(searchTimer);
    if (kind === 'mod' && !instance.loader) return;
    if (!append) {
      searchRequest?.abort();
      searchRequest = new AbortController();
    }
    if (!searchRequest || searchRequest.signal.aborted) return;
    const { signal } = searchRequest;
    const from = source;
    const requestedKind = kind;
    const text = query.value.trim();
    const checked = Array.from(filters.querySelectorAll('fieldset'), (group) =>
      Array.from(group.querySelectorAll<HTMLInputElement>('input:checked'), input => input.value),
    ).filter((group) => group.length);
    const order = sort.value as Sort;
    reset.hidden = checked.length === 0;
    const targetLabel = `Minecraft ${instance.versionId}${requestedKind === 'mod' && instance.loader ? ` · ${instance.loader.kind}` : ''}`;
    find('builder-source-info').textContent = from === 'modrinth' ? `Modrinth · ${targetLabel}` : 'CurseForge · Примеры для демонстрации';
    if (!append) {
      offset = 0;
      otherVersions = false;
      versionObserver.disconnect();
      cards.clear();
      results.replaceChildren();
      results.parentElement!.scrollTop = 0;
      total.textContent = '';
    }
    more.hidden = true;
    otherMinecraft.hidden = true;
    searchStatus.textContent = append ? 'Загружаем ещё проекты…' : `Загружаем каталог ${sourceNames[from]}…`;

    try {
      const target = instanceTarget();
      const projects = (allVersions: boolean) => searchProjects(allVersions ? { loader: target.loader } : target, requestedKind, text, checked, order, offset, signal);
      let page = from === 'modrinth'
        ? await projects(otherVersions)
        : searchCurseForge(text, checked.flat(), order, offset);
      if (signal.aborted) return;
      if (!append && !page.total_hits && text && from === 'modrinth') {
        page = await projects(true);
        if (signal.aborted) return;
        otherVersions = page.total_hits > 0;
      }
      const { hits, total_hits } = page;
      offset += hits.length;
      for (const hit of hits) {
        const choice = { project: hit, source: from, kind: requestedKind };
        if (!cards.has(projectKey(choice))) renderCard(choice);
      }
      total.textContent = `Найдено: ${countFormat.format(total_hits)}`;
      if (otherVersions) {
        searchStatus.textContent = `Для ${targetLabel} по этому запросу ничего не найдено. Показаны проекты для других версий Minecraft. Откройте проект, чтобы выбрать версию.`;
      } else {
        searchStatus.textContent = offset ? '' : `Нет подходящих проектов для ${targetLabel}. Измените запрос, фильтры или выберите другую версию Minecraft.`;
      }
      otherMinecraft.hidden = !actions || (!!offset && !otherVersions);
      more.hidden = !hits.length || offset >= total_hits;
      more.textContent = 'Показать ещё';
      more.onclick = () => { void search(true); };
    } catch {
      if (signal.aborted) return;
      searchStatus.textContent = `Не удалось загрузить каталог ${sourceNames[from]}.`;
      more.hidden = false;
      more.textContent = 'Повторить';
      more.onclick = () => { void search(append); };
    }
  }

  function updateAdd() {
    const saved = selection && draft.get(projectKey(selection));
    const sameVersion = saved?.version.id === versionChoice.value;
    const unchanged = sameVersion && saved.includeDependencies === includeDependencies.checked;
    add.disabled = !versionChoice.value || unchanged;
    add.textContent = unchanged ? 'В черновике' : sameVersion ? 'Сохранить выбор' : saved ? 'Заменить версию' : 'Добавить в сборку';
    installButton.disabled = installing || !versionChoice.value;
    installButton.hidden = !actions || selection?.source !== 'modrinth';
    installAll.disabled = installing || !draft.size;
  }

  async function showProject(choice: Selection, editVersion = false) {
    const { project, source: from, kind } = choice;
    versionRequest?.abort();
    dependencyRequest?.abort();
    versionRequest = new AbortController();
    const { signal } = versionRequest;
    selection = { ...choice };
    versions = [];
    setIcon(find('builder-project-icon'), project.title, project.icon_url);
    projectTitle.textContent = project.title;
    find('builder-project-author').textContent = project.author;
    find('builder-project-description').textContent = project.description || 'Краткое описание не указано.';
    find('builder-project-kind').textContent = kinds[kind].item;
    find('builder-project-source').textContent = sourceNames[from];
    detail.querySelector('label[for=builder-version]')!.textContent = `Версия проекта для Minecraft ${versionLabel(instance)}`;
    setProjectLink(projectLink, choice);
    installStatus.textContent = '';
    versionChoice.disabled = true;
    versionChoice.replaceChildren(new Option('Загружаем версии…', ''));
    latest.hidden = retryVersions.hidden = true;
    alternatives.hidden = true;
    dependencyList.replaceChildren();
    dependencyCount.textContent = '';
    dependencyStatus.textContent = 'Зависимости будут показаны после выбора версии.';
    dependencyOption.hidden = true;
    includeDependencies.checked = false;
    updateAdd();
    if (!detail.open) detail.showModal();
    detail.scrollTop = 0;
    const page = find('builder-project-page');
    page.hidden = from !== 'modrinth';
    if (!page.hidden) {
      page.scrollTop = 0;
      void showProjectPage(page, projectLink.href, async () => {
        const info = await loadProjectPage(project.project_id, signal);
        return { body: info.body, format: 'markdown', images: info.gallery };
      }, signal);
    }

    try {
      const available = await loadVersions(choice, signal);
      if (signal.aborted) return;
      versions = available;
      const key = projectKey(choice);
      const card = cards.get(key);
      if (card) {
        card.latest = versions[0];
        card.versionStatus = `Нет для ${instance.versionId}`;
        updateCard(card);
      }
      if (!versions.length) {
        versionChoice.replaceChildren(new Option(`Нет версии для Minecraft ${instance.versionId}`, ''));
        installStatus.textContent = `Для «${project.title}» нет файла под Minecraft ${versionLabel(instance)}. Выберите другую версию Minecraft или другой проект.`;
        dependencyStatus.textContent = '';
        alternatives.hidden = false;
        gameVersions.replaceChildren(new Option('Загрузка версий Minecraft…', ''));
        gameVersions.disabled = true;
        try {
          const releases = from === 'modrinth' ? await loadProjectVersions({ loader: instance.loader?.kind }, kind, project.project_id, signal) : [];
          if (signal.aborted) return;
          const games = [...new Set(releases.flatMap(v => v.game_versions))].sort((a, b) => b.localeCompare(a, 'en', { numeric: true }));
          gameVersions.replaceChildren(...(games.length ? games.map(v => new Option(v, v)) : [new Option('Нет файлов для этого загрузчика', '')]));
          gameVersions.disabled = !games.length;
        } catch {
          if (!signal.aborted) gameVersions.replaceChildren(new Option('Не удалось получить список версий', ''));
        }
        return;
      }
      versionChoice.replaceChildren(...versions.map((version) => new Option(
        `${version.version_number} · ${versionTypes[version.version_type] ?? version.version_type}`, version.id,
      )));
      const saved = draft.get(key);
      if (saved && versions.some(version => version.id === saved.version.id)) {
        versionChoice.value = saved.version.id;
      }
      versionChoice.disabled = false;
      if (editVersion && document.activeElement === projectTitle) versionChoice.focus();
      void showDependencies();
    } catch {
      if (signal.aborted) return;
      versionChoice.replaceChildren(new Option('Не удалось загрузить версии', ''));
      dependencyStatus.textContent = '';
      retryVersions.hidden = false;
    }
  }

  function makeRow(template: HTMLTemplateElement, name: string, icon: string | null | undefined, meta: string) {
    const row = template.content.cloneNode(true) as DocumentFragment;
    setIcon(row.querySelector('.builder-icon')!, name, icon);
    row.querySelector('strong')!.textContent = name;
    row.querySelector('.builder-meta')!.textContent = meta;
    return row;
  }

  async function showDependencies() {
    dependencyRequest?.abort();
    dependencyRequest = new AbortController();
    const { signal } = dependencyRequest;
    const version = versions.find((item) => item.id === versionChoice.value);
    if (!version || !selection) return;
    const from = selection.source;
    latest.hidden = version !== versions[0];
    const saved = draft.get(projectKey(selection));
    dependencyOption.hidden = !version.dependencies.some(d => d.dependency_type === 'optional');
    includeDependencies.checked = !dependencyOption.hidden && saved?.version.id === version.id && saved.includeDependencies;
    updateAdd();
    const dependencies = version.dependencies;
    dependencyList.replaceChildren();
    dependencyCount.textContent = String(dependencies.length);
    dependencyStatus.textContent = dependencies.length ? 'Загружаем зависимости…' : 'У этой версии нет указанных зависимостей.';
    if (!dependencies.length) return;

    let names: { project?: Pick<ModProject, 'title' | 'icon_url'>; version?: string }[] = [];
    try {
      names = from === 'modrinth' ? await loadDependencyNames(dependencies, signal) : curseForgeDependencyNames(dependencies);
      if (!signal.aborted) dependencyStatus.textContent = '';
    } catch {
      if (!signal.aborted) dependencyStatus.textContent = `Не удалось получить названия из ${sourceNames[from]}.`;
    }
    if (signal.aborted) return;

    dependencies.forEach((dependency, index) => {
      const resolved = names[index];
      const name = resolved?.project?.title ?? dependency.file_name ?? dependency.project_id ?? dependency.version_id ?? 'Проект не указан';
      const row = makeRow(dependencyTemplate, name, resolved?.project?.icon_url, resolved?.version ?? dependency.version_id ?? '');
      const badge = row.querySelector<HTMLElement>('.builder-dependency-tag')!;
      badge.textContent = dependencyTypes[dependency.dependency_type] ?? dependency.dependency_type;
      badge.dataset.type = dependency.dependency_type;
      dependencyList.append(row);
    });
  }

  function addToDraft(choice: Selection, version: ModVersion, includeDependencies: boolean) {
    const key = projectKey(choice);
    draft.set(key, { ...choice, version, includeDependencies });
    renderDraft(draftPanel.hidden ? undefined : key);
    draftStatus.textContent = `В черновике: ${choice.project.title}, версия ${version.version_number}.`;
  }

  function renderDraft(focusKey?: string) {
    find('builder-draft-count').textContent = String(draft.size);
    find('builder-draft-empty').hidden = draft.size > 0;
    installAll.disabled = installing || !draft.size;
    batchStatus.textContent = '';
    const rows = document.createDocumentFragment();
    let focus: HTMLButtonElement | undefined;
    for (const [key, choice] of draft) {
      const { project, kind, source, version, includeDependencies } = choice;
      const meta = [kinds[kind].item, sourceNames[source]];
      if (hasDownloadableDependencies(version)) meta.push(includeDependencies ? 'С необязательными зависимостями' : 'Обязательные зависимости автоматически');
      const row = makeRow(draftTemplate, project.title, project.icon_url, meta.join(' · '));
      const edit = row.querySelector<HTMLButtonElement>('[data-edit]')!;
      edit.querySelector('span')!.textContent = version.version_number;
      edit.title = `Изменить версию ${project.title}: ${version.version_number}`;
      edit.setAttribute('aria-label', edit.title);
      edit.onclick = () => { void showProject(choice, true); };
      if (key === focusKey) focus = edit;
      const remove = row.querySelector<HTMLButtonElement>('[data-remove]')!;
      remove.setAttribute('aria-label', `Удалить ${project.title} из черновика`);
      remove.onclick = () => {
        draft.delete(key);
        renderDraft();
        draftStatus.textContent = `Удалено из черновика: ${project.title}.`;
        draftToggle.focus();
      };
      rows.append(row);
    }
    draftList.replaceChildren(rows);
    for (const card of cards.values()) updateCard(card);
    focus?.focus();
  }

  function configureCatalog() {
    const { title, groups } = kinds[kind];
    find('builder-catalog-title').textContent = title;
    query.placeholder = `Поиск: ${title.toLowerCase()}…`;
    query.setAttribute('aria-label', `Поиск: ${title.toLowerCase()}`);
    filters.replaceChildren();
    for (const [heading, values] of Object.entries(groups)) {
      const group = document.createElement('fieldset');
      const legend = document.createElement('legend');
      legend.textContent = heading;
      group.append(legend);
      for (const [key, title] of Object.entries(values)) {
        const label = document.createElement('label');
        const input = document.createElement('input');
        input.type = 'checkbox';
        input.value = key;
        input.checked = filterChoices.get(kind)?.has(key) ?? false;
        label.append(input, title);
        group.append(label);
      }
      filters.append(group);
    }
  }

  function stopSearch() {
    searchRequest?.abort();
    window.clearTimeout(searchTimer);
    versionObserver.disconnect();
    cards.clear();
    results.replaceChildren();
    started = false;
  }

  if (matchMedia('(max-width: 620px)').matches) settings.querySelector('details')!.open = false;
  filters.onchange = () => {
    filterChoices.set(kind, new Set(Array.from(filters.querySelectorAll<HTMLInputElement>('input:checked'), input => input.value)));
    void search();
  };
  reset.onclick = () => {
    filterChoices.delete(kind);
    for (const input of filters.querySelectorAll<HTMLInputElement>('input:checked')) input.checked = false;
    filters.querySelector('input')!.focus();
    void search();
  };
  for (const button of sourceButtons) {
    button.onclick = () => {
      if (source === button.dataset.source) return;
      source = button.dataset.source as Source;
      for (const input of sourceButtons) input.setAttribute('aria-pressed', String(input === button));
      void search();
    };
  }
  form.onsubmit = (event) => { event.preventDefault(); void search(); };
  sort.onchange = () => { void search(); };
  query.oninput = () => {
    searchRequest?.abort();
    more.hidden = true;
    window.clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => { void search(); }, 280);
  };
  retryVersions.onclick = () => { if (selection) void showProject(selection, true); };
  versionChoice.onchange = () => { void showDependencies(); };
  includeDependencies.onchange = updateAdd;
  find('builder-cancel').onclick = () => detail.close();
  detail.onclose = () => {
    if (detail.open) return;
    versionRequest?.abort();
    dependencyRequest?.abort();
  };
  add.onclick = () => {
    const version = versions.find((item) => item.id === versionChoice.value);
    if (!selection || !version) return;
    detail.close();
    addToDraft(selection, version, includeDependencies.checked);
  };
  installAll.onclick = () => {
    const items = Array.from(draft.values(), ({ source, kind, project, version, includeDependencies }) => ({
      source, kind, projectId: project.project_id, versionId: version.id, includeDependencies,
    }));
    const handled = !installAll.dispatchEvent(new CustomEvent<DraftRequest>('builder:install-all', {
      bubbles: true, cancelable: true, detail: { instanceId: instance.id, items },
    }));
    if (!handled) batchStatus.textContent = 'Установка доступна в настольном лаунчере.';
  };
  if (actions) settings.addEventListener('builder:install-all', async event => {
    event.preventDefault();
    const { instanceId, items } = (event as CustomEvent<DraftRequest>).detail;
    if (installing || instanceId !== instance.id || !items.length) return;
    const target = draft;
    const current = () => settings.open && draft === target;
    installing = true;
    updateAdd();
    batchStatus.textContent = 'Проверяем версии и зависимости…';
    try {
      const report = await actions.installDraft(instanceId, items);
      for (const item of items) {
        const key = `${item.source}:${item.kind}:${item.projectId}`;
        const saved = target.get(key);
        if (saved?.version.id === item.versionId && saved.includeDependencies === item.includeDependencies) target.delete(key);
      }
      if (current()) {
        renderDraft();
        batchStatus.textContent = installResult('Установлено', report);
        if (!installedPanel.hidden) void loadInstalled(instance, kind);
      }
    } catch (error) { if (current()) batchStatus.textContent = String(error); }
    finally { installing = false; updateAdd(); }
  });

  installButton.onclick = async () => {
    const chosen = selection;
    const version = versions.find((item) => item.id === versionChoice.value);
    if (!actions || !chosen || chosen.source !== 'modrinth' || !version || installing) return;
    const { id } = instance;
    const current = () => detail.open && selection === chosen;
    installing = true;
    updateAdd();
    installStatus.textContent = `Устанавливаем ${chosen.project.title} ${version.version_number}…`;
    try {
      const report = await actions.installDraft(id, [{ source: chosen.source, kind: chosen.kind, projectId: chosen.project.project_id, versionId: version.id, includeDependencies: includeDependencies.checked }]);
      if (current()) installStatus.textContent = installResult('Установлено', report);
      if (instance.id === id && kind === chosen.kind && settings.open && !installedPanel.hidden) void loadInstalled(instance, kind);
    } catch (error) {
      if (current()) installStatus.textContent = String(error);
    } finally {
      installing = false;
      updateAdd();
    }
  };
  find('builder-close').onclick = () => { if (!memory.inert) settings.close(); };
  generalTab.onclick = () => showSection('general');
  for (const button of kindTabs) {
    button.onclick = () => {
      const next = button.dataset.kind as ContentKind;
      if (kind !== next) {
        stopSearch();
        kind = next;
        query.value = '';
        source = 'modrinth';
        for (const tab of sourceButtons) tab.setAttribute('aria-pressed', String(tab.dataset.source === source));
        configureCatalog();
      }
      showSection('catalog');
    };
  }
  installedToggle.onclick = () => showSection(installedPanel.hidden ? 'installed' : 'catalog');
  draftToggle.onclick = () => showSection(draftPanel.hidden ? 'draft' : 'catalog');
  find('builder-back').onclick = () => {
    showSection('catalog');
    settings.querySelector<HTMLButtonElement>(`.builder-sections [data-kind="${kind}"]`)!.focus();
  };
  settings.addEventListener('close', () => { if (!settings.open) stopSearch(); });

  return (selected: PlayInstance, section: 'general' | 'catalog' = 'general', memoryMib: number | null = null, defaultMemoryMib = 2048) => {
    stopSearch();
    instance = selected;
    settings.dataset.instanceId = selected.id;
    kind = 'mod';
    source = 'modrinth';
    query.value = '';
    for (const tab of sourceButtons) tab.setAttribute('aria-pressed', String(tab.dataset.source === source));
    configureCatalog();
    draft = drafts.get(instance.id) ?? new Map();
    drafts.set(instance.id, draft);
    find('instance-settings-title').textContent = instance.name;
    find('instance-settings-version').textContent = `Minecraft ${versionLabel(instance)}`;
    defaultMemory = String(defaultMemoryMib);
    savedMemory = memoryMib;
    find('current-default-memory').textContent = `Общий лимит лаунчера: ${defaultMemory} МиБ.`;
    memory.querySelector('[role=status]')!.textContent = '';
    resetMemory();
    draftStatus.textContent = '';
    renderDraft();
    showSection(section);
  };
}

function mountBuilderDialogPreview(root: HTMLElement) {
  const settings = root.querySelector<HTMLDialogElement>('#instance-settings-dialog')!;
  const prepare = mountInstanceSettings(settings);
  return (instance: PlayInstance, section: 'general' | 'catalog' = 'general') => {
    prepare(instance, section);
    settings.showModal();
  };
}

export function mountBuilderPreview(root: HTMLElement, getState: () => PlayState, openOnLoad: boolean,
  openSettings = mountBuilderDialogPreview(root), share?: (id: string) => Promise<void>) {
  const menu = root.querySelector<HTMLElement>('#instance-menu')!;
  const editSettings = menu.querySelector<HTMLButtonElement>('#edit-instance-settings')!;
  const shareButton = menu.querySelector<HTMLButtonElement>('#share-instance')!;
  for (const button of menu.querySelectorAll('button')) button.hidden = button !== editSettings && !(share && button === shareButton);
  root.querySelector<HTMLElement>('#instance-list')!.oncontextmenu = (event) => {
    const card = (event.target as Element).closest<HTMLButtonElement>('button[data-instance-id]');
    const selected = getState().instances.find(({ id }) => id === card?.dataset.instanceId);
    if (!card || !selected) return;
    event.preventDefault();
    menu.querySelector('#instance-menu-title')!.textContent = selected.name;
    editSettings.onclick = () => { menu.hidePopover(); openSettings(selected, 'general'); };
    if (share) shareButton.onclick = () => { menu.hidePopover(); void share(selected.id); };
    card.focus({ preventScroll: true });
    menu.showPopover({ source: card });
    const { left, bottom } = card.getBoundingClientRect();
    const { clientWidth, clientHeight } = document.documentElement;
    menu.style.left = `${Math.max(8, Math.min(event.clientX || left, clientWidth - menu.offsetWidth - 8))}px`;
    menu.style.top = `${Math.max(8, Math.min(event.clientY || bottom, clientHeight - menu.offsetHeight - 8))}px`;
  };

  if (openOnLoad) {
    const selected = getState().instances.find((instance) => instance.loader);
    if (selected) openSettings(selected, 'catalog');
  }
  return (id: string) => {
    const instance = getState().instances.find((item) => item.id === id);
    if (instance) openSettings(instance);
  };
}
