'use strict';

const byId = id => document.getElementById(id);
const sourceButtons = document.querySelectorAll('.sources button');
const kindButtons = document.querySelectorAll('.sections [data-kind]');
const sidebarFilters = byId('filters');
const categoryList = byId('categories');
const projectList = byId('projects');
const installedList = byId('installed');
const draftMods = byId('draft-mods');
const downloadedMods = byId('downloaded-mods');
const downloadButton = byId('download-mods');
const searchBox = byId('search');
const sortBox = byId('sort');
const gameVersionBox = byId('cf-minecraft-version');
const resetButton = byId('reset');
const dialog = byId('project-dialog');
const dialogInstall = byId('project-dialog-install');
const counts = new Intl.NumberFormat('ru', { notation: 'compact', maximumFractionDigits: 1 });
const dates = new Intl.DateTimeFormat('ru', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' });
const shortDates = new Intl.DateTimeFormat('ru', { day: '2-digit', month: '2-digit', year: 'numeric', timeZone: 'UTC' });

const kinds = {
  mod: { title: 'Моды', search: 'модов', loader: 'Fabric' },
  shader: { title: 'Шейдеры', search: 'шейдеров', loader: 'Iris' },
  resourcepack: { title: 'Ресурспаки', search: 'ресурспаков' },
  modpack: { title: 'Готовые сборки', search: 'готовых сборок' },
};
const minecraftVersion = '1.21.4';
const launcherFrame = window.frameElement?.closest('iframe.demo-build-editor-frame');
const supportsMods = !launcherFrame || (launcherFrame.dataset.loader === 'fabric' && launcherFrame.dataset.version === minecraftVersion);
const defaultTarget = `Minecraft ${minecraftVersion}`;
const filtersByScope = new Map();
const installed = new Map();
let source = 'modrinth';
let kind = supportsMods ? 'mod' : 'resourcepack';
let feedbackTimer;

const projectKind = project => project.kind ?? 'mod';
const isMod = project => projectKind(project) === 'mod';
const modEntries = () => [...installed].filter(([project]) => isMod(project));
const projectImage = project => `assets/${project.image ?? `${project.slug}.png`}`;
const latestProjectDate = (project, from) => project[from].files?.[0]?.date ?? project[from].date ?? project.date;
const projectMinecraft = project => project.minecraft ?? minecraftVersion;
const projectLoader = project => project.loader ?? kinds[projectKind(project)].loader;
const curseForgeGameVersions = project => [projectMinecraft(project), ...(project.curseforge.gameVersions ?? [])];
const defaultGameVersion = () => kind === 'shader' || kind === 'resourcepack' ? minecraftVersion : '';

function projectFile(project, from) {
  const entry = installed.get(project);
  if (entry?.from === from) return entry.file;
  const { files, version, date } = project[from];
  if (files?.length) return files[0];
  return { version: version ?? project.version, date: date ?? project.date };
}

function projectUrl(project, from) {
  const { projectBase, projectPaths } = sourceCatalogs[from];
  return `${projectBase}${projectPaths[projectKind(project)]}/${project[from].slug ?? project.slug}`;
}

function targetLabel(minecraft, loader) {
  return loader ? `Minecraft ${minecraft} · ${loader}` : `Minecraft ${minecraft}`;
}

function projectTarget(project) {
  return targetLabel(projectMinecraft(project), projectLoader(project));
}

function currentFilters() {
  const key = `${source}:${kind}`;
  if (!filtersByScope.has(key)) {
    filtersByScope.set(key, { query: '', sort: 'featured', categories: new Set(), gameVersion: defaultGameVersion() });
  }
  return filtersByScope.get(key);
}

function showView(view) {
  for (const id of ['catalog', 'general', 'collection']) byId(id).hidden = id !== view;
  for (const button of kindButtons) {
    button.setAttribute('aria-pressed', String(view === 'catalog' && button.dataset.kind === kind));
  }
  byId('general-button').setAttribute('aria-pressed', String(view === 'general'));
  byId('collection-button').setAttribute('aria-pressed', String(view === 'collection'));
}

function showCatalog() {
  showView('catalog');
  const { title, search } = kinds[kind];
  const context = kind === 'modpack' ? 'Minecraft' : defaultTarget;
  byId('results-title').textContent = title;
  byId('source-info').textContent = `${sourceCatalogs[source].name} · ${context}`;
  searchBox.setAttribute('aria-label', `Поиск ${search}`);
  searchBox.placeholder = `Поиск ${search}…`;
  const filters = currentFilters();
  searchBox.value = filters.query;
  sortBox.value = filters.sort;
  const sortControl = sortBox.parentElement;
  if (source === 'curseforge') gameVersionBox.before(sortControl);
  else searchBox.closest('.search-controls').append(sortControl);
  gameVersionBox.hidden = source !== 'curseforge' || kind === 'mod';
  if (!gameVersionBox.hidden) {
    const versions = projects
      .filter(project => project.curseforge && projectKind(project) === kind)
      .flatMap(curseForgeGameVersions);
    const available = [...new Set(versions)].sort((a, b) => b.localeCompare(a, 'en', { numeric: true }));
    gameVersionBox.replaceChildren(new Option('Все версии', ''), ...available.map(version => new Option(version, version)));
    gameVersionBox.value = filters.gameVersion;
  }
  renderCategories(filters.categories);
  renderProjects();
  byId('catalog').scrollTop = 0;
  sidebarFilters.scrollTop = 0;
  categoryList.scrollTop = 0;
}

function selectSource(next) {
  if (source === next) return;
  source = next;
  document.body.dataset.source = source;
  for (const button of sourceButtons) {
    button.setAttribute('aria-pressed', String(button.dataset.source === source));
  }
  sortBox.options[0].textContent = source === 'curseforge' ? 'Рекомендуемые' : 'По релевантности';
  showCatalog();
}

function clearCategory(id, selected) {
  selected.delete(id);
  categoryList.querySelector(`input[value="${id}"]`).checked = false;
}

function categoryLabel({ id, name }, selected, conflicts = []) {
  const label = document.createElement('label');
  label.className = 'category';
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.value = id;
  input.checked = selected.has(id);
  label.append(input, name);
  input.onchange = () => {
    if (input.checked) {
      selected.add(id);
      for (const conflict of conflicts) clearCategory(conflict, selected);
    } else {
      selected.delete(id);
    }
    renderProjects();
  };
  return label;
}

function renderCategories(selected) {
  const groups = Object.entries(categoryGroups[source][kind]);
  const sections = document.createDocumentFragment();
  for (const [name, categories] of groups) {
    const group = document.createElement('fieldset');
    const legend = document.createElement('legend');
    legend.textContent = name;
    group.append(legend);

    for (const category of categories) {
      const { id, children } = category;
      if (!children) {
        group.append(categoryLabel(category, selected));
        continue;
      }

      const row = document.createElement('div');
      row.className = 'category-row';
      const label = categoryLabel(category, selected, children.map(child => child.id));
      const subcategories = document.createElement('div');
      subcategories.className = 'subcategories';
      subcategories.id = `categories-${id}`;
      subcategories.append(...children.map(child => categoryLabel(child, selected, [id])));

      const expand = document.createElement('button');
      expand.type = 'button';
      expand.className = 'category-expand';
      expand.setAttribute('aria-label', `Подкатегории: ${category.name}`);
      expand.setAttribute('aria-controls', subcategories.id);
      expand.innerHTML = '<svg class="icon" aria-hidden="true"><use href="#i-chevron"/></svg>';
      const setExpanded = visible => {
        subcategories.hidden = !visible;
        expand.setAttribute('aria-expanded', String(visible));
      };
      setExpanded(selected.has(id) || children.some(child => selected.has(child.id)));
      expand.onclick = () => setExpanded(subcategories.hidden);
      label.addEventListener('change', event => {
        if (event.target.checked) setExpanded(true);
      });
      row.append(label, expand);
      group.append(row, subcategories);
    }
    sections.append(group);
  }
  categoryList.replaceChildren(sections);
}

function renderCurseForgeFilters(selected, categoryNames, gameVersion) {
  const chips = byId('cf-chips');
  const { loader } = kinds[kind];
  const compatibility = kind === 'mod' ? [loader, minecraftVersion] : [loader].filter(Boolean);
  chips.replaceChildren();
  for (const text of compatibility) {
    const chip = document.createElement('span');
    chip.className = 'cf-chip';
    chip.title = 'Совместимость с текущей сборкой';
    chip.textContent = text;
    chips.append(chip);
  }
  for (const id of selected) {
    const name = categoryNames.get(id);
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'cf-chip';
    chip.textContent = `${name} ×`;
    chip.setAttribute('aria-label', `Убрать фильтр: ${name}`);
    chip.onclick = () => {
      clearCategory(id, selected);
      renderProjects();
      sidebarFilters.querySelector('summary').focus();
    };
    chips.append(chip);
  }
  const count = selected.size + Number(Boolean(gameVersion));
  byId('cf-filter-count').textContent = count ? ` / ${count}` : '';
}

function renderProjects() {
  const { query, sort, categories: selected, gameVersion } = currentFilters();
  const curseForge = source === 'curseforge';
  const text = query.trim().toLocaleLowerCase('ru');
  const categoryNames = new Map();
  const activeGroups = [];
  for (const group of Object.values(categoryGroups[source][kind])) {
    const matches = new Set();
    for (const category of group) {
      const parentSelected = selected.has(category.id);
      for (const item of [category, ...(category.children ?? [])]) {
        categoryNames.set(item.id, item.name);
        if (parentSelected || selected.has(item.id)) matches.add(item.id);
      }
    }
    if (matches.size) activeGroups.push(matches);
  }

  const visible = projects.filter(project => projectKind(project) === kind && project[source] &&
    (!curseForge || !gameVersion || curseForgeGameVersions(project).includes(gameVersion)) &&
    activeGroups.every(group => project[source].categories.some(id => group.has(id))) &&
    `${project.title} ${project.author} ${project.description}`.toLocaleLowerCase('ru').includes(text));
  if (sort === 'downloads') visible.sort((a, b) => b[source].downloads - a[source].downloads);
  if (sort === 'updated') visible.sort((a, b) => latestProjectDate(b, source).localeCompare(latestProjectDate(a, source)));
  if (sort === 'name') visible.sort((a, b) => a.title.localeCompare(b.title, 'ru'));

  const versionChanged = curseForge && gameVersion !== defaultGameVersion();
  resetButton.hidden = !query && selected.size === 0 && sort === 'featured' && !versionChanged;
  byId('result-count').textContent = `Найдено: ${visible.length}`;
  byId('no-results').hidden = visible.length > 0;
  if (curseForge) renderCurseForgeFilters(selected, categoryNames, gameVersion);
  projectList.replaceChildren(...visible.map(project => projectRow(project, source, categoryNames, gameVersion)));
  projectList.parentElement.scrollTop = 0;
}

function projectRow(project, from, categoryNames, gameVersion) {
  const curseForge = from === 'curseforge';
  const template = byId(curseForge ? 'cf-project-template' : 'project-template');
  const row = template.content.firstElementChild.cloneNode(true);
  const name = row.querySelector('.project-name');
  const action = row.querySelector('.project-action');
  const { categories, downloads } = project[from];
  row.querySelector('img').src = projectImage(project);
  name.textContent = project.title;
  name.onclick = () => openProject(project, from);
  row.querySelector('.project-author').textContent = project.author;
  row.querySelector('.project-description').textContent = project.description;
  row.querySelector('.project-downloads span').textContent = counts.format(downloads);
  const link = row.querySelector('.project-link');
  link.href = projectUrl(project, from);
  link.setAttribute('aria-label', `Страница проекта: ${project.title}`);

  const tags = row.querySelector('.project-tags');
  const labels = categories.slice(0, 3).map(id => categoryNames.get(id));
  if (curseForge) {
    row.querySelector('.cf-type').textContent = kinds[projectKind(project)].title;
    const date = row.querySelector('time');
    date.dateTime = latestProjectDate(project, from);
    date.textContent = shortDates.format(new Date(date.dateTime));
    const minecraft = row.querySelector('.cf-minecraft');
    minecraft.querySelector('span').textContent = gameVersion || projectMinecraft(project);
    row.querySelector('.cf-file-version').remove();
    const loader = row.querySelector('.cf-project-loader');
    const label = projectLoader(project);
    loader.hidden = !label;
    loader.querySelector('span').textContent = label ?? '';
  } else {
    if (project.kind === 'modpack') labels.unshift(projectTarget(project));
    const version = row.querySelector('.version-button');
    const fileVersion = projectFile(project, from).version;
    version.onclick = name.onclick;
    version.querySelector('span').textContent = fileVersion;
    version.setAttribute('aria-label', `Версия ${fileVersion}: ${project.title}`);
    version.title = fileVersion;
  }
  for (const text of labels) {
    const tag = document.createElement('li');
    tag.className = 'tag';
    tag.textContent = text;
    tags.append(tag);
  }

  action.dataset.install = project.slug;
  action.onclick = () => addProject(project, from);
  updateInstallButton(action, project, from);
  return row;
}

function openProject(project, from) {
  const file = projectFile(project, from);
  byId('project-dialog-image').src = projectImage(project);
  byId('project-dialog-title').textContent = project.title;
  byId('project-dialog-source').textContent = `${sourceCatalogs[from].name} · ${project.author}`;
  byId('project-dialog-description').textContent = project.description;
  const version = byId('project-dialog-version');
  version.hidden = from === 'curseforge' && isMod(project);
  version.textContent = `Версия: ${file.version}`;
  byId('project-dialog-target').textContent = projectTarget(project);
  const time = byId('project-dialog-date');
  time.dateTime = file.date;
  time.textContent = `Обновление: ${dates.format(new Date(time.dateTime))}`;
  const hint = byId('project-dialog-hint');
  if (isMod(project) && from === 'modrinth') hint.textContent = 'После добавления откройте «В сборке → Моды» и нажмите «Скачать» в черновике.';
  else if (project.kind === 'modpack') hint.textContent = 'Готовая сборка появится отдельно в списке «Мои сборки».';
  else hint.textContent = 'Дополнение появится в списке текущей сборки.';
  byId('project-link').href = projectUrl(project, from);
  dialogInstall.dataset.install = project.slug;
  updateInstallButton(dialogInstall, project, from);
  dialogInstall.onclick = () => {
    dialog.close();
    addProject(project, from);
  };
  dialog.showModal();
}

function updateInstallButton(button, project, from) {
  const entry = installed.get(project);
  const curseForgeInstall = from === 'curseforge';
  const adding = entry?.status === 'adding';
  let label = curseForgeInstall ? 'Установить' : 'Добавить';
  let icon = curseForgeInstall ? 'download' : 'plus';
  if (entry) {
    if (adding) label = curseForgeInstall ? 'Установка…' : 'Добавляем…';
    else label = curseForgeInstall ? 'Установлено' : (project.kind === 'modpack' ? 'Добавлена' : 'В сборке');
    icon = adding ? 'clock' : 'check';
  }
  button.disabled = Boolean(entry);
  button.setAttribute('aria-label', `${label}: ${project.title}`);
  button.querySelector('span').textContent = label;
  button.querySelector('use').setAttribute('href', `#i-${icon}`);
  const row = button.closest('.project');
  const progress = row?.querySelector('.install-progress');
  if (progress) progress.hidden = !adding;
}

function refreshInstallButtons(project) {
  const button = projectList.querySelector(`[data-install="${project.slug}"]`);
  if (button) updateInstallButton(button, project, source);
  if (dialog.open && dialogInstall.dataset.install === project.slug) {
    updateInstallButton(dialogInstall, project, source);
  }
}

function addProject(project, from) {
  if (installed.has(project)) return;
  const queued = isMod(project) && from === 'modrinth';
  const entry = { from, file: projectFile(project, from), status: queued ? 'queued' : 'adding' };
  installed.set(project, entry);
  refreshInstallButtons(project);

  if (queued) {
    renderCollection();
    notify(`Добавлен в черновик: ${project.title}`);
    return;
  }

  window.setTimeout(() => {
    entry.status = 'ready';
    entry.enabled = true;
    if (inCurrentCollection(project)) renderCollection();
    refreshInstallButtons(project);
    notify(`${project.kind === 'modpack' ? 'Добавлена сборка' : 'Добавлено в сборку'}: ${project.title}`);
  }, 750);
}

function downloadMods() {
  const batch = modEntries().filter(([, entry]) => entry.status === 'queued');
  if (!batch.length) return;
  for (const [, entry] of batch) entry.status = 'downloading';
  renderCollection();

  window.setTimeout(() => {
    const remaining = batch.filter(([project, entry]) => installed.get(project) === entry);
    if (!remaining.length) return;
    for (const [, entry] of remaining) {
      entry.status = 'ready';
      entry.enabled = true;
    }
    renderCollection();
    notify(`Скачано модов: ${remaining.length}`);
  }, 750);
}

function inCurrentCollection(project) {
  return (project.kind === 'modpack') === (kind === 'modpack');
}

function renderCollection() {
  const focused = document.activeElement;
  const focusedId = focused?.closest('#collection .installed-row') ? focused.id : '';
  const pack = kind === 'modpack';
  const label = pack ? 'Мои сборки' : 'В сборке';
  byId('collection-label').textContent = label;
  byId('collection-title').textContent = label;
  byId('collection-mods').hidden = pack || !supportsMods;
  const draft = [];
  const downloaded = [];
  const others = [];
  for (const [project, entry] of installed) {
    if (entry.status === 'adding' || !inCurrentCollection(project)) continue;
    const row = installedRow(project, entry);
    if (!isMod(project)) others.push(row);
    else if (entry.status === 'ready') downloaded.push(row);
    else draft.push(row);
  }
  draftMods.replaceChildren(...draft);
  downloadedMods.replaceChildren(...downloaded);
  installedList.replaceChildren(...others);
  updateCollectionControls();
  if (focusedId) byId(focusedId)?.focus();
}

function installedRow(project, entry) {
  const { from, file, status } = entry;
  const row = byId('installed-template').content.firstElementChild.cloneNode(true);
  const image = row.querySelector('img');
  image.onerror = () => { image.hidden = true; };
  image.src = projectImage(project);
  image.hidden = false;
  row.querySelector('strong').textContent = project.title;
  row.querySelector('.collection-row-description').textContent = project.description;
  const detail = project.kind === 'modpack' ? projectTarget(project) : kinds[projectKind(project)].title;
  row.querySelector('.collection-row-meta').textContent = `${sourceCatalogs[from].name} · ${file.version} · ${detail}`;
  row.querySelector('.mod-download-status').hidden = status !== 'downloading';
  if (isMod(project) && status === 'ready') {
    const label = byId('mod-toggle-template').content.firstElementChild.cloneNode(true);
    const toggle = label.querySelector('input');
    const state = label.querySelector('span');
    toggle.id = `mod-toggle-${project.slug}`;
    toggle.setAttribute('aria-label', `Использовать в сборке: ${project.title}`);
    toggle.checked = entry.enabled;
    const showState = () => { state.textContent = toggle.checked ? 'Вкл.' : 'Выкл.'; };
    toggle.onchange = () => {
      entry.enabled = toggle.checked;
      showState();
    };
    showState();
    row.querySelector('.collection-row-actions').prepend(label);
  }
  const remove = row.querySelector('button');
  remove.id = `collection-remove-${project.slug}`;
  remove.setAttribute('aria-label', `Убрать: ${project.title}`);
  remove.onclick = () => {
    const neighbor = row.nextElementSibling ?? row.previousElementSibling;
    row.remove();
    installed.delete(project);
    updateCollectionControls();
    refreshInstallButtons(project);
    (neighbor?.querySelector('button') ?? byId('back-to-catalog')).focus();
    notify(`Убрано из списка: ${project.title}`);
  };
  return row;
}

function updateCollectionControls() {
  const pack = kind === 'modpack';
  const draft = draftMods.children.length;
  const downloaded = downloadedMods.children.length;
  const others = installedList.children.length;
  byId('collection-count').textContent = String(draft + downloaded + others);
  const empty = byId('empty-collection');
  empty.hidden = others > 0 || (!pack && supportsMods);
  empty.querySelector('p').textContent = pack ? 'Здесь появятся добавленные готовые сборки.' : 'Добавьте ресурспаки из каталога.';
  byId('empty-draft-mods').hidden = draft > 0;
  byId('empty-downloaded-mods').hidden = downloaded > 0;
  byId('collection-addons-title').hidden = pack || others === 0;
  const downloading = modEntries().some(([, entry]) => entry.status === 'downloading');
  downloadButton.hidden = draft === 0;
  downloadButton.disabled = downloading;
  downloadButton.querySelector('span').textContent = downloading ? 'Скачивание…' : 'Скачать';
}

function notify(message) {
  const feedback = byId('feedback');
  window.clearTimeout(feedbackTimer);
  feedback.textContent = message;
  feedbackTimer = window.setTimeout(() => { feedback.textContent = ''; }, 3000);
}

function resetFilters() {
  const filters = currentFilters();
  filters.query = searchBox.value = '';
  filters.sort = sortBox.value = 'featured';
  if (!gameVersionBox.hidden) filters.gameVersion = gameVersionBox.value = defaultGameVersion();
  filters.categories.clear();
  for (const input of categoryList.querySelectorAll('input:checked')) input.checked = false;
  renderProjects();
  searchBox.focus();
}

function initMemorySettings() {
  const slider = byId('memory-slider');
  const input = byId('memory-value');
  const inherit = byId('use-default-memory');
  const scale = byId('memory-scale');
  const ticks = byId('memory-ticks');
  const min = Number(slider.min);
  const max = Number(slider.max);
  const defaultMemory = () => Number(launcherFrame?.dataset.defaultMemory || slider.defaultValue);
  let customMemory;
  const position = value => `${100 * (value - min) / (max - min)}%`;

  for (const { value } of slider.list.options) {
    const tick = document.createElement('span');
    tick.textContent = value;
    tick.style.setProperty('--memory-position', position(Number(value)));
    ticks.append(tick);
  }

  function paintSlider() {
    scale.style.setProperty('--memory-fill', position(slider.valueAsNumber));
    slider.setAttribute('aria-valuetext', `${input.value} МиБ`);
  }

  function showMemory(value) {
    slider.valueAsNumber = value;
    input.valueAsNumber = value;
    paintSlider();
  }

  slider.oninput = () => {
    customMemory = slider.valueAsNumber;
    input.value = slider.value;
    paintSlider();
  };
  input.oninput = () => {
    if (!input.validity.valid) return;
    customMemory = input.valueAsNumber;
    slider.valueAsNumber = customMemory;
    paintSlider();
  };
  input.onchange = () => {
    const value = input.valueAsNumber;
    if (Number.isFinite(value)) customMemory = Math.min(max, Math.max(min, Math.round(value)));
    showMemory(customMemory);
  };
  inherit.onchange = () => {
    slider.disabled = input.disabled = inherit.checked;
    if (!inherit.checked) customMemory ??= Math.min(max, Math.max(min, defaultMemory()));
    showMemory(inherit.checked ? defaultMemory() : customMemory);
  };
  if (launcherFrame) window.addEventListener('gmfn-memory-change', () => {
    if (inherit.checked) showMemory(defaultMemory());
  });
  inherit.onchange();
}

if (launcherFrame) {
  const { name, target, version, loader, loaderName } = launcherFrame.dataset;
  document.documentElement.dataset.embedded = '';
  byId('pack-name').textContent = byId('overview-name').textContent = name;
  byId('pack-target').textContent = target;
  byId('overview-version').textContent = version;
  if (loader !== 'fabric') byId('overview-loader').textContent = loaderName;
  const back = byId('back-to-library');
  back.hidden = false;
  back.onclick = () => launcherFrame.dispatchEvent(new Event('gmfn-back-to-library'));
  if (!supportsMods) {
    byId('missing-loader').hidden = false;
    for (const button of kindButtons) {
      button.hidden = button.dataset.kind === 'mod' || button.dataset.kind === 'shader';
    }
  }
}

for (const button of sourceButtons) button.onclick = () => selectSource(button.dataset.source);
for (const button of kindButtons) {
  button.onclick = () => {
    if (button.getAttribute('aria-pressed') === 'true') return;
    if (kind !== button.dataset.kind) {
      kind = button.dataset.kind;
      renderCollection();
    }
    showCatalog();
  };
}
byId('general-button').onclick = () => showView('general');
byId('collection-button').onclick = () => showView('collection');
downloadButton.onclick = downloadMods;
byId('back-to-catalog').onclick = () => {
  showView('catalog');
  document.querySelector(`.sections [data-kind="${kind}"]`).focus();
};
searchBox.oninput = () => {
  currentFilters().query = searchBox.value;
  renderProjects();
};
sortBox.onchange = () => {
  currentFilters().sort = sortBox.value;
  renderProjects();
};
gameVersionBox.onchange = () => {
  currentFilters().gameVersion = gameVersionBox.value;
  renderProjects();
};
resetButton.onclick = byId('clear-search').onclick = resetFilters;
sidebarFilters.open = !matchMedia('(max-width: 620px)').matches;
initMemorySettings();
renderCollection();
showCatalog();
if (launcherFrame?.dataset.section === 'general' || !supportsMods) showView('general');
