import { Channel, invoke } from '@tauri-apps/api/core';
import markup from '../../../demo/build-editor/index.html?raw';
import { versionLabel, type PlayInstance } from '../play-screen';
import { categoryGroups, projects, releases, projectUrl, sources, titles, type Category, type Groups, type Project, type Release, type Source } from './desktop-catalog';
import { loadDependencyNames, loadProjectPage, type CatalogKind, type ContentKind, type ProjectImage } from './modrinth';
import { showProjectPage } from './project-page';
import { connectGeneral } from './editor-general';
import { downloadRows, rollbackMod, scanAddons, type Progress } from './content-updates';
import { ArrowUp, createElement, History } from 'lucide';

type Actions = {
  getModUpdateCheck(): boolean;
  setModUpdateCheck(enabled: boolean): Promise<void>;
  getMemory(): number | null;
  setMemory(limit: number | null): Promise<void>;
  contentChanged(): Promise<void>;
  library(): readonly PlayInstance[];
  selectPack(id: string): Promise<void>;
  importPack(source: Source, project: string, version: string): Promise<void>;
  chooseMinecraft(version?: string): void;
};
type ProjectCard = Pick<Project, 'title' | 'description' | 'icon_url'>;
type Choice = { project: ProjectCard & Pick<Project, 'project_id' | 'slug'>; source: Source; kind: CatalogKind };
type FileEntry = {
  fileName: string; enabled: boolean; kind: ContentKind; skipUpdates?: boolean;
  project?: { source: Source; id: string; card?: ProjectCard };
};
type Draft = { choice: Choice; release?: Release; includeDependencies: boolean };
type InstallReport = { installed: string[]; skipped: string[] };
const maxCurseCategories = 10;
const keyOf = (c: Choice) => `${c.source}:${c.kind}:${c.project.project_id}`;
const automaticVersion = (c: Choice) => c.source === 'curseforge' && c.kind === 'mod';
const counts = new Intl.NumberFormat('ru', { notation: 'compact', maximumFractionDigits: 1 });
// Catalog summaries sometimes arrive with stray line breaks or tag words; keep cards on one line.
const summary = (text?: string | null) => (text ?? '').replace(/\s+/g, ' ').trim().slice(0, 260);

export function connectEditor(frame: HTMLIFrameElement, instance: PlayInstance, actions: Actions) {
  const doc = frame.contentDocument!;
  const template = doc.createElement('template');
  template.innerHTML = markup.slice(markup.indexOf('<main class="editor">'), markup.indexOf('</body>'));
  template.content.querySelectorAll('.overview img').forEach(img => img.removeAttribute('src'));
  const symbols = doc.createElement('template');
  symbols.innerHTML = markup.slice(markup.indexOf('<svg class="symbol-library"'), markup.indexOf('<main class="editor">'));
  doc.body.replaceChildren(symbols.content, template.content);
  const find = <T extends HTMLElement = HTMLElement>(id: string) => doc.getElementById(id) as T;
  const button = (id: string) => find<HTMLButtonElement>(id);
  const clone = <T extends HTMLElement>(id: string) => find<HTMLTemplateElement>(id).content.firstElementChild!.cloneNode(true) as T;
  const search = find<HTMLInputElement>('search'), sort = find<HTMLSelectElement>('sort'), game = find<HTMLSelectElement>('cf-minecraft-version');
  const list = find('projects'), categoryList = find('categories'), reset = button('reset');
  const filterPanel = find<HTMLDetailsElement>('filters');
  const sortControl = sort.parentElement!, searchControls = search.closest('.search-controls')!;
  const dialog = find<HTMLDialogElement>('project-dialog'), confirm = button('project-dialog-install');
  const projectPage = find('project-dialog-page');
  const versionChoice = doc.createElement('select');
  versionChoice.id = 'project-dialog-version';
  versionChoice.className = 'project-version-select';
  const versionField = doc.createElement('label');
  versionField.className = 'project-version-field';
  const versionLabelText = doc.createElement('span');
  versionLabelText.textContent = 'Версия проекта';
  versionField.append(versionLabelText, versionChoice);
  find('project-dialog-version').replaceWith(versionField);
  const optional = doc.createElement('label'), include = doc.createElement('input'); include.type = 'checkbox';
  optional.append(include, ' Загружать необязательные зависимости'); find('project-dialog-hint').after(optional);
  const more = doc.createElement('button'); more.type = 'button'; more.className = 'secondary'; list.after(more);
  const website = doc.createElement('a'); website.className = 'secondary'; website.textContent = 'Открыть сайт CurseForge'; website.hidden = true; more.after(' ', website);
  const other = doc.createElement('button'); other.type = 'button'; other.className = 'secondary'; other.textContent = 'Добавить другую версию Minecraft'; other.onclick = () => actions.chooseMinecraft(); find('no-results').append(other);
  const draft = new Map<string, Draft>(), versionCache = new Map<string, Promise<Release[]>>();
  const editorLifetime = new AbortController();
  doc.defaultView?.addEventListener('pagehide', () => editorLifetime.abort(), { once: true });
  const groupCache = new Map<string, Groups>();
  const legacyCards = new Map<string, Promise<ProjectCard | undefined>>();
  let files: FileEntry[] = [], source: Source = 'modrinth', kind: CatalogKind = instance.loader ? 'mod' : 'resourcepack';
  let active: 'general' | 'catalog' | 'collection' = 'general';
  let request = new AbortController(), detail = 0, fileRead = 0, groupRead = 0, offset = 0, timer = 0, feedbackTimer = 0;
  let pageRequest: AbortController | undefined;
  let changing = false;
  let downloading: string | null = null;
  let shaderOfferShown = false;
  const kindTabs = doc.querySelectorAll<HTMLButtonElement>('.sections [data-kind]');
  const sourceTabs = doc.querySelectorAll<HTMLButtonElement>('.sources [data-source]');
  const feedback = (text: string) => {
    find('feedback').textContent = text; window.clearTimeout(feedbackTimer);
    feedbackTimer = window.setTimeout(() => { find('feedback').textContent = ''; }, 8500);
  };
  connectGeneral(frame, instance, actions);
  find('back-to-library').hidden = false;
  button('back-to-library').onclick = () => frame.dispatchEvent(new Event('gmfn-back-to-library'));
  const gameVersion = () => kind === 'modpack' ? game.value : instance.versionId;
  const filters = () => [...categoryList.querySelectorAll('fieldset')].map(group => [...group.querySelectorAll<HTMLInputElement>('input:checked')].map(input => input.value)).filter(g => g.length);

  function link(anchor: HTMLAnchorElement, url: string) {
    anchor.href = url;
    anchor.onclick = e => { e.preventDefault(); void invoke('open_project', { url: anchor.href }).catch(e => feedback(String(e))); };
  }
  function icon(img: HTMLImageElement, url?: string | null) {
    img.hidden = !url;
    if (url) { img.onerror = () => { img.hidden = true; }; img.src = url; }
    else img.removeAttribute('src');
  }
  // A project card keeps its icon cell even without a picture; hiding the <img> would move
  // the text into the 60px column and squeeze every word onto its own line.
  function cardIcon(img: HTMLImageElement, url?: string | null) {
    img.hidden = false;
    img.onerror = () => img.removeAttribute('src');
    if (url) img.src = url; else img.removeAttribute('src');
  }
  function options(choice: Choice) {
    const target = choice.kind === 'modpack' ? game.value : instance.versionId;
    const key = `${keyOf(choice)}:${target}`;
    let cached = versionCache.get(key);
    if (!cached) {
      cached = releases(instance, choice.source, choice.kind, choice.project.project_id, target, editorLifetime.signal);
      versionCache.set(key, cached);
      void cached.catch(() => { if (versionCache.get(key) === cached) versionCache.delete(key); });
    }
    return cached;
  }
  let updateScan = 0;
  let availableUpdates = new Set<string>();

  async function refreshAvailableUpdates() {
    const scan = ++updateScan;
    availableUpdates.clear();
    collection();
    if (!actions.getModUpdateCheck() || !files.some(file => file.kind === 'mod' && !file.skipUpdates)) return;
    const report = await scanAddons(instance.id, true);
    if (scan !== updateScan || active !== 'collection' || !frame.isConnected || !actions.getModUpdateCheck()) return;
    availableUpdates = new Set(report.updates.filter(update => update.current.kind === 'mod' && !update.rollback)
      .map(update => update.current.fileName));
    collection();
    if (report.warnings.length) feedback(report.warnings.join(' '));
  }

  async function readFiles() {
    const n = ++fileRead;
    try {
      const rows = await Promise.all((['mod', 'shader', 'resourcepack'] as const).map(async kind => {
        const list = await invoke<Omit<FileEntry, 'kind'>[]>('content_files', { id: instance.id, kind });
        return list.map(f => ({ ...f, kind }));
      }));
      if (n !== fileRead) return;
      const next = rows.flat();
      // A background refresh must not replace the switch or button under the user's pointer.
      if (JSON.stringify(next) !== JSON.stringify(files)) {
        files = next;
        if (active === 'collection') void refreshAvailableUpdates();
        else collection();
      }
    } catch (error) { if (n === fileRead) feedback(String(error)); }
  }
  function loadLegacyCards() {
    for (const source of ['modrinth', 'curseforge'] as const) {
      const ids = [...new Set(files.flatMap(({ project }) =>
        project?.source === source && !project.card && !legacyCards.has(`${source}:${project.id}`) ? [project.id] : []))];
      for (let start = 0; start < ids.length; start += 50) {
        const projects = ids.slice(start, start + 50);
        const batch = invoke<Record<string, ProjectCard>>('content_project_cards', { id: instance.id, source, projects });
        for (const id of projects) {
          const key = `${source}:${id}`;
          legacyCards.set(key, batch.then(cards => Object.hasOwn(cards, id) ? cards[id] : undefined, () => {
            legacyCards.delete(key);
            return undefined;
          }));
        }
      }
    }
  }
  async function change(job: () => Promise<void>) {
    if (changing) return;
    const confirmWasDisabled = confirm.disabled;
    changing = true; doc.querySelector('main')!.inert = true; confirm.disabled = true;
    try { await job(); }
    catch (error) { if (dialog.open) find('project-dialog-hint').textContent = String(error); else feedback(String(error)); }
    finally { changing = false; doc.querySelector('main')!.inert = false; confirm.disabled = confirmWasDisabled; }
  }
  async function install(items: Draft[], anchor: HTMLElement) {
    const rows = downloadRows(doc);
    anchor.after(rows.list);
    const progress = new Channel<Progress>(({ file }) => { if (file) rows.update(file); });
    try {
      return await invoke<InstallReport>('content_install_draft', { id: instance.id, progress, items: items.map(({ choice, release, includeDependencies }) => ({
        source: choice.source, kind: choice.kind, projectId: choice.project.project_id, versionId: release?.id ?? null, includeDependencies,
      })) });
    } finally {
      progress.onmessage = () => {};
      rows.list.remove();
    }
  }
  function report(text: string, { installed, skipped }: InstallReport) {
    const names = installed.length ? installed.join(', ') : 'ничего не загружено';
    return skipped.length ? `${text}: ${names}. Не найдены зависимости: ${skipped.join(', ')}` : `${text}: ${names}`;
  }
  function installedPack(choice: Choice, version: string) {
    return actions.library().find(i => i.catalogPack?.source === choice.source && i.catalogPack.project === choice.project.project_id && i.catalogPack.version === version);
  }
  function syncDraftButtons(root: ParentNode) {
    for (const add of root.querySelectorAll<HTMLButtonElement>('[data-project]')) {
      const saved = draft.has(add.dataset.project!);
      add.querySelector('span')!.textContent = saved ? 'В черновике' : 'В сборку';
      add.querySelector('use')!.setAttribute('href', saved ? '#i-check' : '#i-plus');
      add.closest('.project')?.toggleAttribute('data-draft', saved);
    }
  }
  const shaderLoader = /(^|[^a-z])(iris|oculus|optifine)([^a-z]|$)/i;
  const hasShaderLoader = () => files.some(f => f.kind === 'mod'
    && (shaderLoader.test(f.fileName) || shaderLoader.test(f.project?.card?.title ?? '')));
  async function offerShaderSupport() {
    if (!instance.loader || shaderOfferShown || hasShaderLoader()) return;
    shaderOfferShown = true;
    const forge = instance.loader.kind === 'forge';
    const source: Source = forge ? 'curseforge' : 'modrinth';
    const name = forge ? 'Oculus' : 'Iris Shaders';
    let project: string | undefined;
    try {
      // Iris is published for Fabric; Quilt loads it as well, so the search uses the Fabric facet.
      const target = instance.loader.kind === 'quilt' ? { ...instance, loader: { ...instance.loader, kind: 'fabric' as const } } : instance;
      const found = await projects(target, source, 'mod', name, [], 'relevance', 0, instance.versionId, new AbortController().signal);
      project = (found.hits.find(hit => hit.slug === (forge ? 'oculus' : 'iris')) ?? found.hits[0])?.project_id;
    } catch { /* The hint still explains where to find the mod. */ }
    const hint = doc.createElement('dialog');
    const form = doc.createElement('form'); form.method = 'dialog';
    form.innerHTML = '<h2></h2><p></p><div class="dialog-actions"><button type="submit" class="secondary" value="later">Позже</button><button type="button" class="action" value="install"><svg class="icon" aria-hidden="true"><use href="#i-download"/></svg><span></span></button></div>';
    form.querySelector('h2')!.textContent = 'Мод для шейдеров';
    const text = form.querySelector('p')!;
    text.textContent = project
      ? `Для шейдеров нужен ${name}. Он ещё не установлен в этой сборке.`
      : `Для шейдеров нужен ${name}. Добавьте его в разделе «Моды».`;
    const installButton = form.querySelector<HTMLButtonElement>('[value=install]')!;
    installButton.querySelector('span')!.textContent = project ? `Установить ${name}` : 'Открыть моды';
    installButton.onclick = () => { void (async () => {
      if (!project) { hint.close(); kind = 'mod'; view('catalog'); return; }
      installButton.disabled = true;
      try {
        const result = await invoke<InstallReport>('content_install', { id: instance.id, source, kind: 'mod', project, version: null });
        hint.close();
        await readFiles(); await actions.contentChanged();
        feedback(report('Установлено', result));
      } catch (error) { text.textContent = String(error); installButton.disabled = false; }
    })(); };
    hint.addEventListener('close', () => { shaderOfferShown = false; hint.remove(); });
    hint.append(form); doc.body.append(hint); hint.showModal();
    form.querySelector<HTMLButtonElement>('[value=later]')!.focus();
  }
  async function apply(choice: Choice, release?: Release, withOptional = false) {
    if (choice.kind === 'mod') {
      draft.set(keyOf(choice), { choice, release, includeDependencies: withOptional });
      collection(); feedback(`В черновике: ${choice.project.title}`);
      if (dialog.open) dialog.close();
      return;
    }
    await change(async () => {
      find('project-dialog-hint').textContent = 'Проверяем и загружаем файлы…';
      if (choice.kind !== 'modpack') feedback('Загрузка файлов…');
      if (choice.kind === 'modpack' && release) {
        const pack = installedPack(choice, release.id);
        if (pack) await actions.selectPack(pack.id);
        else await actions.importPack(choice.source, choice.project.project_id, release.id);
      } else {
        const result = await install([{ choice, release, includeDependencies: withOptional }], find('project-dialog-hint'));
        await readFiles();
        feedback(report('Установлено', result));
        if (choice.kind === 'shader') await offerShaderSupport();
      }
      if (dialog.open) dialog.close();
    });
  }

  async function showProject(choice: Choice, pin?: string, installed = false) {
    const automatic = automaticVersion(choice);
    const generation = ++detail;
    const current = () => generation === detail && dialog.open;
    find('project-dialog-title').textContent = choice.project.title;
    find('project-dialog-description').textContent = summary(choice.project.description);
    find('project-dialog-source').textContent = `${sources[choice.source]} · ${titles[choice.kind]}`;
    const projectLink = find<HTMLAnchorElement>('project-link');
    const base = projectUrl(choice.source, choice.kind, choice.project.slug || (choice.source === 'modrinth' ? choice.project.project_id : undefined));
    icon(find('project-dialog-image'), choice.project.icon_url);
    link(projectLink, base);
    find('project-dialog-target').textContent = choice.kind === 'modpack' ? 'Отдельная сборка' : `Minecraft ${versionLabel(instance)}`;
    find('project-dialog-date').textContent = ''; optional.hidden = true;
    find('project-dialog-hint').textContent = installed ? '' : 'Ищем совместимые версии…';
    versionChoice.onchange = null;
    versionChoice.hidden = installed || automatic;
    versionField.hidden = versionChoice.hidden;
    confirm.hidden = installed;
    versionChoice.replaceChildren(); versionChoice.disabled = confirm.disabled = true;
    versionChoice.setAttribute('aria-label', 'Версия проекта');
    versionLabelText.textContent = 'Версия проекта';
    confirm.querySelector('span')!.textContent = 'Загрузка…';
    if (!dialog.open) dialog.showModal();
    dialog.scrollTop = projectPage.scrollTop = 0;
    pageRequest?.abort();
    pageRequest = new AbortController();
    const { signal } = pageRequest;
    void showProjectPage(projectPage, base, async () => {
      if (choice.source === 'modrinth') {
        const page = await loadProjectPage(choice.project.project_id, signal);
        return { body: page.body, format: 'markdown', images: page.gallery };
      }
      const page = await invoke<{ slug: string; description: string; screenshots: ProjectImage[] }>('curse_project_page', {
        id: instance.id, project: Number(choice.project.project_id),
      });
      if (!signal.aborted) link(projectLink, projectUrl(choice.source, choice.kind, page.slug));
      return { body: page.description, format: 'html', images: page.screenshots };
    }, signal, url => { void invoke('open_project', { url }).catch(error => feedback(String(error))); });
    if (installed) return;
    try {
      const versions = await options(choice);
      if (!current()) return;
      if (!versions.length) {
        if (automatic) {
          find('project-dialog-hint').textContent = `Нет совместимого файла для Minecraft ${versionLabel(instance)}.`;
          confirm.querySelector('span')!.textContent = 'Недоступно';
          return;
        }
        find('project-dialog-hint').textContent = 'Для этой версии Minecraft нет файла. Можно создать сборку на другой версии.';
        const all = choice.source === 'modrinth' ? await releases(instance, choice.source, choice.kind, choice.project.project_id, '', signal) : [];
        if (!current()) return;
        const games = [...new Set(all.flatMap(release => release.games ?? []))];
        versionChoice.setAttribute('aria-label', 'Другая версия Minecraft');
        versionLabelText.textContent = 'Другая версия Minecraft';
        versionChoice.replaceChildren(...games.map(v => new Option(v, v)));
        versionChoice.disabled = !games.length;
        confirm.querySelector('span')!.textContent = 'Добавить другую версию Minecraft';
        confirm.disabled = false;
        confirm.onclick = () => { dialog.close(); actions.chooseMinecraft(versionChoice.value || undefined); };
        return;
      }
      const saved = draft.get(keyOf(choice));
      if (!automatic) {
        const choices = versions.map(v => new Option(v.name, v.id));
        if (choice.kind === 'mod') choices.unshift(new Option('Подобрать автоматически', ''));
        versionChoice.replaceChildren(...choices);
        const selected = pin ?? saved?.release?.id;
        if (selected && choices.some(option => option.value === selected)) versionChoice.value = selected;
        versionChoice.disabled = false;
      }
      confirm.disabled = false;
      const selectVersion = async () => {
        const selected = versionChoice.value;
        const pinned = versions.find(v => v.id === selected);
        const release = pinned ?? versions[0];
        confirm.onclick = () => { void apply(choice, pinned, include.checked); };
        find('project-dialog-date').textContent = release.date ? new Date(release.date).toLocaleDateString('ru') : '';
        if (choice.kind === 'modpack') find('project-dialog-target').textContent = release.games?.join(', ') ?? 'Minecraft';
        optional.hidden = !release.dependencies.some(d => d.dependency_type === 'optional');
        include.checked = !optional.hidden && saved?.release?.id === pinned?.id && !!saved?.includeDependencies;
        confirm.querySelector('span')!.textContent = choice.kind === 'modpack' ? installedPack(choice, release.id) ? 'Открыть сборку' : 'Установить отдельную сборку' : choice.kind === 'mod' ? 'В черновик сборки' : 'Установить';
        const required = release.dependencies.filter(d => d.dependency_type === 'required');
        const hint = find('project-dialog-hint');
        hint.textContent = choice.kind === 'modpack' ? 'Сборка получит собственную игровую папку и карточку в библиотеке.' : required.length ? `Обязательных зависимостей: ${required.length}. Будут установлены автоматически.` : '';
        if (required.length && choice.source === 'modrinth') {
          try {
            const names = await loadDependencyNames(required, signal);
            if (current() && selected === versionChoice.value) hint.textContent = `Обязательные зависимости: ${names.map((n,i) => n.project?.title ?? required[i].project_id ?? required[i].version_id).join(', ')}.`;
          } catch { /* Installation resolves dependencies independently. */ }
        }
      };
      versionChoice.onchange = selectVersion; void selectVersion();
    } catch (error) { if (current()) { find('project-dialog-hint').textContent = String(error); confirm.querySelector('span')!.textContent = 'Повторить'; confirm.disabled = false; confirm.onclick = () => { void showProject(choice); }; } }
  }
  dialog.oncancel = e => { if (changing) e.preventDefault(); };
  dialog.onclose = () => { if (!dialog.open) pageRequest?.abort(); };
  dialog.querySelector('form')!.onsubmit = e => { if (changing) e.preventDefault(); };

  function card(project: Project) {
    const choice = { project, source, kind };
    const automatic = automaticVersion(choice);
    const cf = source === 'curseforge', row = clone<HTMLLIElement>(cf ? 'cf-project-template' : 'project-template');
    cardIcon(row.querySelector('img')!, project.icon_url);
    row.querySelector('.project-name')!.textContent = project.title;
    row.querySelector('.project-author')!.textContent = project.author;
    row.querySelector('.project-description')!.textContent = summary(project.description);
    row.querySelector('.project-downloads span')!.textContent = counts.format(project.downloads);
    link(row.querySelector('.project-link')!, projectUrl(source, kind, project.slug));
    row.querySelector('.project-tags')!.replaceChildren(...project.display_categories.slice(0, 5).map(c => { const tag = doc.createElement('li'); tag.className = 'tag'; tag.textContent = c; return tag; }));
    const select = row.querySelector<HTMLSelectElement>('.cf-file-version');
    if (automatic) select?.remove();
    if (cf) {
      row.querySelector('time')!.textContent = project.updated ? new Date(project.updated).toLocaleDateString('ru') : '';
      row.querySelector('.cf-minecraft span')!.textContent = gameVersion() || 'Любая версия';
      row.querySelector<HTMLElement>('.cf-project-loader')!.hidden = kind !== 'mod';
      row.querySelector('.cf-project-loader span')!.textContent = instance.loader?.kind ?? '';
    }
    const open = () => { void showProject(choice, select?.value || undefined); };
    row.querySelector<HTMLButtonElement>('.project-name')!.onclick = open;
    row.onclick = event => {
      if ((event.target as Element).closest('a, button, select, label') || doc.getSelection()?.toString()) return;
      open();
    };
    const versionButton = row.querySelector<HTMLButtonElement>('.version-button');
    if (versionButton) { versionButton.onclick = open; versionButton.querySelector('span')!.textContent = 'Версия'; }
    const add = row.querySelector<HTMLButtonElement>('.project-action')!;
    if (choice.kind === 'mod') {
      add.dataset.project = keyOf(choice);
      syncDraftButtons(row);
    } else {
      add.querySelector('span')!.textContent = 'Установить';
    }
    add.onclick = async () => {
      if (choice.kind === 'modpack' || draft.has(keyOf(choice))) { open(); return; }
      if (automatic) { await apply(choice); return; }
      add.disabled = true;
      try {
        const versions = await options(choice), release = versions.find(v => v.id === select?.value) ?? versions[0];
        if (!release) throw new Error('Нет совместимой версии.');
        await apply(choice, choice.kind === 'mod' ? undefined : release);
      } catch (error) { feedback(String(error)); } finally { add.disabled = false; }
    };
    if (automatic) return row;
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      observer.disconnect();
      void options(choice).then(versions => {
        if (!row.isConnected || !versions.length) return;
        if (select) { select.replaceChildren(...versions.map(v => new Option(v.name, v.id))); select.hidden = false; select.setAttribute('aria-label', `Версия ${project.title}`); }
        if (versionButton) versionButton.querySelector('span')!.textContent = versions[0].name;
      }).catch(() => {}); // Clicking the version retries and reports errors in the detail window.
    });
    request.signal.addEventListener('abort', () => observer.disconnect(), { once: true });
    observer.observe(row); return row;
  }
  async function searchPage(append = false) {
    window.clearTimeout(timer);
    if (!append) { request.abort(); request = new AbortController(); offset = 0; list.replaceChildren(); }
    const { signal } = request;
    chips();
    website.hidden = more.hidden = find('no-results').hidden = true; find('result-count').textContent = 'Загрузка…';
    try {
      const page = await projects(instance, source, kind, search.value.trim(), filters(), sort.value, offset, gameVersion(), signal);
      if (signal.aborted) return;
      list.append(...page.hits.map(card)); offset += page.hits.length;
      find('result-count').textContent = `Найдено: ${page.total_hits}`; find('no-results').hidden = !!offset;
      more.hidden = !page.hits.length || offset >= page.total_hits; more.textContent = 'Показать ещё'; more.onclick = () => { void searchPage(true); };
    } catch (error) {
      if (signal.aborted) return;
      find('result-count').textContent = String(error); more.hidden = false; more.textContent = 'Повторить'; more.onclick = () => { void searchPage(append); };
      if (source === 'curseforge') { link(website, projectUrl(source, kind)); website.hidden = false; }
    }
  }

  function chips() {
    const categories = [...categoryList.querySelectorAll<HTMLInputElement>('input')];
    const checked = categories.filter(input => input.checked);
    const selectedVersion = !game.hidden && game.value;
    reset.hidden = !checked.length && !selectedVersion && !sort.selectedIndex && !search.value.trim();
    const count = checked.length + Number(!!selectedVersion);
    find('cf-filter-count').textContent = count ? ` / ${count}` : '';
    const bar = find('cf-chips'); bar.replaceChildren();
    if (source !== 'curseforge') return;
    for (const input of categories) input.disabled = !input.checked && checked.length >= maxCurseCategories;
    if (kind !== 'modpack') {
      const target = doc.createElement('span'); target.className = 'cf-chip'; target.textContent = `Minecraft ${versionLabel(instance)}`;
      bar.append(target);
    }
    function addChip(name: string, clear: () => void) {
      const chip = doc.createElement('button'); chip.type = 'button'; chip.className = 'cf-chip'; chip.textContent = `${name} ×`;
      chip.setAttribute('aria-label', `Убрать фильтр: ${name}`);
      chip.onclick = () => { clear(); filterPanel.querySelector('summary')!.focus(); };
      bar.append(chip);
    }
    if (selectedVersion) addChip(`Minecraft ${selectedVersion}`, () => { game.value = ''; void searchPage(); });
    for (const input of checked) addChip(input.parentElement!.textContent!, () => input.click());
  }
  function filterRow(c: Category): HTMLElement {
    const label = doc.createElement('label'); label.className = 'category';
    const input = doc.createElement('input'); input.type = 'checkbox'; input.value = c.id; label.append(input, c.name);
    if (!c.children?.length) return label;
    const tree = doc.createElement('details'), summary = doc.createElement('summary'); summary.textContent = c.name;
    const children = doc.createElement('div'); children.className = 'subcategories';
    children.append(label, ...c.children.map(filterRow)); tree.append(summary, children); return tree;
  }
  async function configure() {
    const n = ++groupRead;
    find('results-title').textContent = titles[kind]; search.placeholder = `Поиск: ${titles[kind].toLowerCase()}…`; search.setAttribute('aria-label', search.placeholder);
    find('source-info').textContent = `${sources[source]} · ${kind === 'modpack' ? 'Готовые сборки Minecraft' : `Minecraft ${versionLabel(instance)}`}`;
    game.hidden = source !== 'curseforge' || kind !== 'modpack';
    if (!game.hidden && game.options.length < 2) {
      game.replaceChildren(new Option('Все версии', ''), new Option(instance.versionId, instance.versionId));
      void invoke<{ versions: { id: string }[] }>('catalog').then(c => { const v = game.value; game.replaceChildren(new Option('Все версии', ''), ...c.versions.map(g => new Option(g.id, g.id))); game.value = v; }).catch(error => feedback(String(error)));
    }
    const cf = source === 'curseforge';
    doc.body.dataset.source = source;
    if (cf) game.before(sortControl);
    else searchControls.append(sortControl);
    sort.replaceChildren(new Option(cf ? 'По популярности' : 'По релевантности', 'relevance'), new Option('По загрузкам', 'downloads'), new Option('По обновлению', 'updated'));
    if (cf) sort.append(new Option('Сначала новые', 'newest'), new Option('По названию', 'name'));
    for (const tab of sourceTabs) tab.setAttribute('aria-pressed', String(tab.dataset.source === source));
    categoryList.textContent = cf ? 'Загружаем категории…' : '';
    void searchPage();
    const key = `${source}:${kind}`;
    try {
      const groups = groupCache.get(key) ?? await categoryGroups(instance.id, source, kind); groupCache.set(key, groups);
      if (n !== groupRead) return;
      categoryList.replaceChildren();
      for (const [name, categories] of Object.entries(groups)) {
        if (!categories.length) continue;
        const group = doc.createElement('fieldset'), legend = doc.createElement('legend');
        legend.textContent = cf ? `${name} (до ${maxCurseCategories})` : name;
        group.append(legend, ...categories.map(filterRow)); categoryList.append(group);
      }
      if (!categoryList.childElementCount) categoryList.textContent = 'Для этого раздела нет категорий.';
    } catch (error) { if (n === groupRead) categoryList.textContent = String(error); }
  }

  function paintRow(el: HTMLLIElement, name: string, description: string, image?: string | null, open?: () => void) {
    icon(el.querySelector('img')!, image);
    const title = el.querySelector('strong')!;
    if (open) {
      const button = doc.createElement('button');
      button.type = 'button';
      button.className = 'project-name';
      button.textContent = name;
      button.onclick = open;
      title.replaceChildren(button);
    } else {
      title.textContent = name;
    }
    const text = el.querySelector<HTMLElement>('.collection-row-description')!;
    text.textContent = text.title = summary(description);
    text.hidden = !description;
  }
  function row(name: string, description: string, image: string | null | undefined, meta: string) {
    const el = clone<HTMLLIElement>('installed-template');
    paintRow(el, name, description, image);
    el.querySelector('.collection-row-meta')!.textContent = meta;
    return el;
  }
  function collection() {
    const packs = kind === 'modpack', installed = find('installed'), mods = find('downloaded-mods'), queue = find('draft-mods');
    installed.replaceChildren(); mods.replaceChildren(); queue.replaceChildren();
    find('collection-label').textContent = find('collection-title').textContent = packs ? 'Мои сборки' : 'В сборке';
    find('collection-mods').hidden = packs || !instance.loader;
    const entries = actions.library().filter(i => i.catalogPack);
    find('collection-count').textContent = String(packs ? entries.length : draft.size + files.length);
    const empty = find('empty-collection');
    empty.hidden = packs ? !!entries.length : !!instance.loader || !!files.length;
    empty.querySelector('p')!.textContent = packs ? 'Здесь появятся добавленные готовые сборки.' : 'Добавьте шейдеры или ресурспаки из каталога.';
    syncDraftButtons(list);
    find('collection-addons-title').hidden = packs || files.every(f => f.kind === 'mod');
    if (packs) {
      for (const pack of entries) {
        const el = row(pack.name, '', null, versionLabel(pack)), open = el.querySelector('button')!; open.textContent = 'Открыть'; open.onclick = () => { void actions.selectPack(pack.id).catch(e => feedback(String(e))); }; installed.append(el);
      }
      return;
    }
    find('empty-draft-mods').hidden = !!draft.size; button('download-mods').hidden = !draft.size;
    find('empty-downloaded-mods').hidden = files.some(f => f.kind === 'mod');
    for (const [key, item] of draft) {
      const { project, source } = item.choice;
      const el = row(project.title, project.description, project.icon_url, `${sources[source]} · ${item.release?.name ?? 'Версия автоматически'}`);
      el.toggleAttribute('data-draft', true);
      if (downloading === key) {
        el.dataset.downloading = 'true';
        const status = el.querySelector<HTMLElement>('.mod-download-status')!;
        status.hidden = false; status.textContent = 'Скачивается…';
      }
      const edit = doc.createElement('button'); edit.className = 'secondary'; edit.textContent = automaticVersion(item.choice) ? 'Зависимости' : 'Версия'; edit.onclick = () => { void showProject(item.choice); };
      el.querySelector('.collection-row-actions')!.prepend(edit);
      el.querySelector<HTMLButtonElement>('button:last-child')!.onclick = () => { draft.delete(key); collection(); };
      queue.append(el);
    }
    if (active === 'collection') loadLegacyCards();
    for (const f of files) {
      const fileName = f.fileName.replace(/\.disabled$/, '');
      const project = f.project, card = project?.card, name = card?.title || fileName;
      const meta = project ? `${sources[project.source]} · ${fileName}` : f.kind === 'mod' ? 'Локальный файл' : titles[f.kind];
      const el = row(name, card?.description ?? '', card?.icon_url, meta), remove = el.querySelector('button')!;
      function showInstalled(title: string, description: string, icon_url: string | null) {
        if (!project) return;
        const choice = { source: project.source, kind: f.kind, project: { project_id: project.id, slug: '', title, description, icon_url } };
        paintRow(el, title, description, icon_url, () => { void showProject(choice, undefined, true); });
      }
      showInstalled(name, card?.description ?? '', card?.icon_url ?? null);
      const toggle = clone<HTMLLabelElement>('mod-toggle-template'), input = toggle.querySelector('input')!;
      input.checked = f.enabled; input.setAttribute('aria-label', `Использовать ${name}`); remove.before(toggle);
      if (f.kind === 'mod') {
        if (!f.skipUpdates && availableUpdates.has(f.fileName)) {
          const badge = doc.createElement('p');
          badge.className = 'mod-update-available';
          badge.append(createElement(ArrowUp), 'Доступно обновление');
          el.querySelector('.collection-row-copy')!.append(badge);
        }
        const preference = doc.createElement('label');
        preference.className = 'mod-update-preference';
        const skip = doc.createElement('input');
        skip.type = 'checkbox';
        skip.checked = !!f.skipUpdates;
        skip.setAttribute('aria-label', `Не проверять обновления: ${name}`);
        preference.append(skip, 'Не проверять обновления');
        el.querySelector('.collection-row-copy')!.append(preference);
        skip.onchange = () => { void change(async () => {
          try {
            await invoke('set_mod_update_excluded', { id: instance.id, fileName: f.fileName, excluded: skip.checked });
            await readFiles();
          } finally {
            skip.checked = !!files.find(file => file.fileName === f.fileName && file.kind === 'mod')?.skipUpdates;
          }
        }); };
        const rollback = doc.createElement('button');
        rollback.className = 'secondary rollback-mod';
        rollback.title = `Откатить версию мода ${name}`;
        rollback.setAttribute('aria-label', rollback.title);
        rollback.setAttribute('aria-haspopup', 'dialog');
        rollback.append(createElement(History));
        toggle.before(rollback);
        rollback.onclick = () => { void change(async () => {
          if (!await rollbackMod(doc, instance.id, f.fileName, name)) return;
          await readFiles();
          await actions.contentChanged();
          feedback('Установлена выбранная версия мода.');
        }); };
      }
      if (project && !card) {
        void legacyCards.get(`${project.source}:${project.id}`)?.then(details => {
          if (!details || !el.isConnected) return;
          const title = details.title || fileName;
          showInstalled(title, details.description, details.icon_url);
          input.setAttribute('aria-label', `Использовать ${title}`);
        });
      }
      toggle.querySelector('span')!.textContent = f.enabled ? 'Вкл.' : 'Выкл.';
      input.onchange = () => { void change(async () => {
        try { await invoke('content_toggle', { id: instance.id, kind: f.kind, fileName: f.fileName, enabled: input.checked }); }
        finally { await readFiles(); }
      }); };
      remove.onclick = () => { remove.textContent = 'Подтвердить'; remove.onclick = () => { void change(async () => {
        await invoke('content_remove', { id: instance.id, kind: f.kind, fileName: f.fileName }); await readFiles(); if (f.kind === 'mod') await actions.contentChanged();
      }); }; };
      (f.kind === 'mod' ? mods : installed).append(el);
    }
  }
  button('download-mods').onclick = () => { void change(async () => {
    const items = [...draft.entries()], status = find('draft-download-status');
    if (!items.length) return;
    const total: InstallReport = { installed: [], skipped: [] }, failures: string[] = [];
    try {
      for (const [index, [key, item]] of items.entries()) {
        downloading = key;
        status.textContent = `Скачивается ${index + 1} из ${items.length}: ${item.choice.project.title}`;
        collection();
        try {
          const row = find('draft-mods').querySelector<HTMLElement>('[data-downloading] .mod-download-status');
          const result = await install([item], row ?? status);
          total.installed.push(...result.installed);
          total.skipped.push(...result.skipped);
          draft.delete(key);
        } catch (error) {
          failures.push(`${item.choice.project.title}: ${error}`);
        }
        await readFiles();
      }
      await actions.contentChanged();
      const text = report('Установлено', { installed: [...new Set(total.installed)], skipped: [...new Set(total.skipped)] });
      feedback(failures.length ? `${text}. Не установлены: ${failures.join('; ')}` : text);
    } finally {
      downloading = null;
      status.textContent = '';
      collection();
    }
  }); };
  function view(next: typeof active) {
    active = next;
    for (const id of ['general', 'catalog', 'collection']) find(id).hidden = id !== next;
    for (const b of kindTabs) b.setAttribute('aria-pressed', String(next === 'catalog' && b.dataset.kind === kind));
    button('general-button').setAttribute('aria-pressed', String(next === 'general'));
    button('collection-button').setAttribute('aria-pressed', String(next === 'collection'));
    if (next === 'catalog') { void configure(); collection(); }
    else {
      window.clearTimeout(timer); request.abort(); request = new AbortController();
      if (next === 'collection') {
        collection();
        const previous = files;
        void readFiles().then(() => { if (files === previous && active === 'collection') void refreshAvailableUpdates(); });
      }
    }
  }
  for (const b of kindTabs) {
    b.hidden = !instance.loader && b.dataset.kind !== 'resourcepack';
    b.onclick = () => { kind = b.dataset.kind as CatalogKind; search.value = game.value = ''; view('catalog'); };
  }
  for (const b of sourceTabs) b.onclick = () => { source = b.dataset.source as Source; game.value = ''; void configure(); };
  button('general-button').onclick = () => view('general');
  button('collection-button').onclick = () => view(active === 'collection' ? 'catalog' : 'collection');
  button('back-to-catalog').onclick = () => view('catalog');
  categoryList.onchange = () => { void searchPage(); };
  button('clear-search').onclick = reset.onclick = () => {
    search.value = ''; sort.selectedIndex = 0; game.value = '';
    for (const input of categoryList.querySelectorAll<HTMLInputElement>('input:checked')) input.checked = false;
    void searchPage();
  };
  search.oninput = () => { request.abort(); window.clearTimeout(timer); timer = window.setTimeout(() => { void searchPage(); }, 260); };
  sort.onchange = game.onchange = () => { void searchPage(); };
  filterPanel.open = !matchMedia('(max-width: 620px)').matches;
  view('general'); void readFiles();
}
