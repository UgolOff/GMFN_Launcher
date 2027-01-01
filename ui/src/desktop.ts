import { Channel, invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { loaderNames, mountPlayScreen, versionLabel, type PlayInstance, type PlayState } from './play-screen';
import { mountTabs } from './tabs';
import { mountSharing } from './sharing';
import { mountAppearance } from './appearance';
import { mountToTop } from './to-top';
import { mountWhatsNew } from './whats-new';
import { decorateVersionCards } from './launcher-demo/preview';
import { mountDesktopLayout, type Profile } from './profiles';
import { renderVersionActivity, showDuration, type VersionActivity } from './launcher-demo/statistics';
import { mountBuildEditor } from './launcher-demo/build-editor';
import { connectEditor } from './builder/desktop-editor';
import { checkAddons, downloadRows, type Progress, type Report } from './builder/content-updates';
import { createElement, ArrowRightLeft, FolderOpen, GalleryThumbnails, Image, ImageOff, PackageSearch, Pencil, Pin, PinOff, RefreshCw, Settings, Share2, Trash2, Undo2, UserRoundMinus } from 'lucide';

type Filters = { snapshots: boolean; betas: boolean; alphas: boolean };
type InstanceSort = 'name' | 'lastLaunched' | 'playtime';
type RenamePolicy = 'ask' | 'always' | 'never';
type BannerKind = 'hero' | 'thumbnail';
type LibraryInstance = PlayInstance & { memoryMib: number | null; skipModUpdateCheck?: boolean };
type LibraryState = Omit<PlayState, 'instances'> & {
  accounts: Profile[];
  playActivity?: Record<string, { versionId: string; launches: number; lastLaunch: number; durationMs: number }>;
  selectedAccount: string | null;
  instances: LibraryInstance[];
  localNickname: string | null;
  settings: {
    filters: Filters;
    defaultMemoryMib: number;
    syncGameOptions: boolean;
    fullscreen: boolean | null;
    discordRpc: boolean;
    checkModUpdates: boolean;
    minimizeWhenIdle: boolean;
    instanceSort?: InstanceSort;
    renamePolicy?: RenamePolicy;
  };
};
type Catalog = { versions: { id: string; kind: string }[]; refreshError: string | null; refreshDue?: boolean };
type LaunchStatus = { text: string; percent?: number };
type Migration = { state: LibraryState; instance: LibraryInstance; transferred: number; skipped: { name: string; reason: string }[] };

export async function startDesktop(root: HTMLElement) {
  const appearance = mountAppearance(root);
  mountToTop(root);
  const layout = mountDesktopLayout(root, selectAccount, openRemoveAccount);
  mountWhatsNew(root);
  const status = root.querySelector<HTMLElement>('#launcher-status')!;
  const launchProgress = root.querySelector<HTMLProgressElement>('#launch-progress')!;
  const launchFiles = root.querySelector<HTMLElement>('#launch-file-progress')!;
  const fileProgress = new Map<string, ReturnType<typeof downloadRows>>();
  const catalog = root.querySelector<HTMLDialogElement>('#catalog-dialog')!;
  const catalogForm = catalog.querySelector('form')!;
  const catalogInfo = catalog.querySelector('[role=status]')!;
  const catalogFields = catalog.querySelector<HTMLElement>('#catalog-fields')!;
  const catalogImport = catalog.querySelector<HTMLElement>('#catalog-import')!;
  const catalogImportChoices = catalog.querySelector<HTMLElement>('#catalog-import-choices')!;
  const catalogLinkImport = catalog.querySelector<HTMLElement>('#catalog-link-import')!;
  const catalogPrismImport = catalog.querySelector<HTMLElement>('#catalog-prism-import')!;
  const importLinkTile = catalog.querySelector<HTMLButtonElement>('#import-catalog-link')!;
  const importPrismTile = catalog.querySelector<HTMLButtonElement>('#import-catalog-prism')!;
  const importPackTile = catalog.querySelector<HTMLButtonElement>('#import-pack')!;
  const migrationResult = root.querySelector<HTMLDialogElement>('#migration-result')!;
  const account = root.querySelector<HTMLFormElement>('#account-form')!;
  const accountStatus = account.querySelector('[role=status]')!;
  const elyForm = root.querySelector<HTMLFormElement>('#demo-ely-form')!;
  const elyLogin = elyForm.querySelector<HTMLInputElement>('#ely-login')!;
  const elyPassword = elyForm.querySelector<HTMLInputElement>('#ely-password')!;
  const elyTotpField = elyForm.querySelector<HTMLElement>('#ely-totp-field')!;
  const elyTotp = elyForm.querySelector<HTMLInputElement>('#ely-totp')!;
  const elySubmit = elyForm.querySelector<HTMLButtonElement>('#ely-submit')!;
  const elyStatus = elyForm.querySelector<HTMLElement>('#ely-status')!;
  const removeAccountDialog = root.querySelector<HTMLDialogElement>('#remove-account-dialog')!;
  const profileStatus = root.querySelector('#profile-status')!;
  const login = root.querySelector<HTMLButtonElement>('#microsoft-login')!;
  const deviceLogin = root.querySelector<HTMLButtonElement>('#device-login')!;
  const cancelLogin = root.querySelector<HTMLButtonElement>('#cancel-login')!;
  const loginStatus = root.querySelector('#login-status')!;
  const settings = root.querySelector<HTMLFormElement>('#settings-form')!;
  const directoryForm = root.querySelector<HTMLFormElement>('#directory-form')!;
  const directory = directoryForm.querySelector<HTMLInputElement>('#data-directory')!;
  const pickDirectory = directoryForm.querySelector<HTMLButtonElement>('#pick-directory')!;
  const checkModUpdates = settings.querySelector<HTMLInputElement>('#check-mod-updates')!;
  const minimizeWhenIdle = settings.querySelector<HTMLInputElement>('#minimize-when-idle')!;
  const menu = root.querySelector<HTMLElement>('#instance-menu')!;
  const instanceSort = root.querySelector<HTMLSelectElement>('#instance-sort')!;
  const pinButton = menu.querySelector<HTMLButtonElement>('#pin-instance')!;
  const checkUpdates = menu.querySelector<HTMLButtonElement>('#check-content-updates')!;
  const menuIcons = {
    'edit-instance-settings': Settings, 'pin-instance': Pin, 'migrate-instance': ArrowRightLeft,
    'share-instance': Share2, 'review-mods': PackageSearch, 'check-content-updates': RefreshCw,
    'open-game-folder': FolderOpen, 'rename-instance': Pencil, 'choose-banner': Image,
    'reset-banner': ImageOff, 'choose-thumbnail': GalleryThumbnails, 'reset-thumbnail': Undo2,
    'remove-instance': Trash2, 'remove-account': UserRoundMinus,
  };
  for (const [id, icon] of Object.entries(menuIcons)) {
    root.querySelector(`#${id}`)!.prepend(createElement(icon));
  }
  const rename = root.querySelector<HTMLDialogElement>('#rename-dialog')!;
  const remove = root.querySelector<HTMLDialogElement>('#remove-instance-dialog')!;
  const stopDialog = root.querySelector<HTMLDialogElement>('#stop-dialog')!;
  const removeButton = menu.querySelector<HTMLButtonElement>('#remove-instance')!;
  const migrateButton = menu.querySelector<HTMLButtonElement>('#migrate-instance')!;
  const search = catalog.querySelector<HTMLInputElement>('#version-search')!;
  const list = catalog.querySelector<HTMLElement>('#versions')!;
  const emptyList = catalog.querySelector<HTMLElement>('#versions-empty')!;
  const addToLibrary = catalog.querySelector<HTMLButtonElement>('[type=submit]')!;
  const name = catalog.querySelector<HTMLInputElement>('#build-name')!;
  const nickname = account.querySelector<HTMLInputElement>('#nickname')!;
  const defaultMemory = settings.querySelector<HTMLInputElement>('#default-memory')!;
  const syncOptions = settings.querySelector<HTMLInputElement>('#sync-game-options')!;
  const discordRpc = settings.querySelector<HTMLInputElement>('#discord-rpc')!;
  const settingsChanges = settings.querySelector<HTMLElement>('#settings-changes')!;
  const renameName = rename.querySelector<HTMLInputElement>('#rename-name')!;
  const renamePrompt = rename.querySelector<HTMLElement>('#rename-folder-prompt')!;
  const renameKeepFolder = rename.querySelector<HTMLButtonElement>('#rename-keep-folder')!;
  const renameWithFolder = rename.querySelector<HTMLButtonElement>('#rename-with-folder')!;
  const renameSubmit = rename.querySelector<HTMLButtonElement>('#rename-submit')!;
  const resetBannerButton = menu.querySelector<HTMLButtonElement>('#reset-banner')!;
  const resetThumbnailButton = menu.querySelector<HTMLButtonElement>('#reset-thumbnail')!;
  const bannerFile = root.querySelector<HTMLInputElement>('#banner-file')!;
  const addButton = root.querySelector<HTMLButtonElement>('#add-version')!;
  const filterNames = { snapshot: 'snapshots', old_beta: 'betas', old_alpha: 'alphas' } as const;
  const versionFilters = Object.entries(filterNames).map(([kind, key]) => ({
    kind, key, input: catalog.querySelector<HTMLInputElement>(`#${key}`)!,
  }));
  const kindNames: Record<string, string> = { release: 'релиз', snapshot: 'снапшот', old_beta: 'бета', old_alpha: 'альфа' };

  let state: LibraryState;
  let pendingSelection: { id: string; saved: Promise<LibraryState> } | undefined;
  let versions: Catalog['versions'] = [];
  let visibleVersions: Catalog['versions'] = [];
  let selectedVersion = '';
  let catalogLoaded = false;
  let pendingFilters: Filters | undefined;
  let catalogRequest = 0;
  let migrationSource: LibraryInstance | undefined;
  let pendingLaunch: string | null = null;
  let menuInstanceId: string;
  let writes = Promise.resolve();
  let savingSettings: Promise<void> | undefined;
  const running = new Set<string>();
  const messages = new Map<string, LaunchStatus>();
  const banners = new Map<string, string | null | undefined>();
  const thumbnails = new Map<string, string | null | undefined>();
  const playing = new Map<string, number>();
  const stopping = new Set<string>();
  const modCounts = new Map<string, number | null>();
  let timer: number | undefined;
  let idleTimer: number | undefined;
  let webviewBackground = false;
  const launchButton = root.querySelector<HTMLButtonElement>('#launch-button')!;
  const editions = root.querySelector<HTMLElement>('#edition-switch')!;
  editions.hidden = !navigator.userAgent.includes('Windows NT');
  let bedrock = !editions.hidden && localStorage.getItem('gmfn.edition') === 'bedrock';
  let openingBedrock = false;
  let bedrockError = '';
  const bedrockVersions = root.querySelector<HTMLElement>('#bedrock-versions')!;
  let preview = localStorage.getItem('gmfn.bedrock.channel') === 'preview';
  const playPanel = root.querySelector<HTMLElement>('#play-panel')!;
  function animateEdition(forward: boolean, channelOnly = false) {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const direction = forward ? 1 : -1;
    const targets = playPanel.querySelectorAll(channelOnly
      ? '#instance-detail, #launch-button, .hero-art'
      : '.hero-art, .bedrock-landscape, #edition-switch ~ div, #bedrock-versions, [aria-labelledby="library-title"]');
    for (const target of targets) {
      const art = target.matches('.hero-art, .bedrock-landscape');
      target.animate([
        { opacity: 0, transform: art ? 'scale(1.055)' : `translateX(${direction * 18}px)` },
        { opacity: 1, transform: 'none' },
      ], { duration: art ? 480 : 320, easing: 'cubic-bezier(.2,.8,.2,1)' });
    }
  }
  for (const button of bedrockVersions.querySelectorAll('button')) {
    button.onclick = () => {
      if (preview === (button.dataset.channel === 'preview')) return;
      preview = !preview;
      localStorage.setItem('gmfn.bedrock.channel', preview ? 'preview' : 'stable');
      bedrockError = '';
      display();
      animateEdition(preview, true);
    };
  }
  function chooseEdition(next: boolean) {
    if (bedrock === next || !state) return;
    bedrock = next;
    localStorage.setItem('gmfn.edition', bedrock ? 'bedrock' : 'java');
    cancelPendingLaunch();
    display();
    animateEdition(next);
  }
  for (const button of editions.querySelectorAll('button')) {
    button.onclick = () => chooseEdition(button.dataset.edition === 'bedrock');
  }
  async function launchBedrock() {
    openingBedrock = true;
    bedrockError = '';
    display();
    try {
      await invoke('launch_bedrock', { preview });
    } catch (error) {
      bedrockError = String(error);
    } finally {
      openingBedrock = false;
      display();
    }
  }
  const playIcon = launchButton.querySelector('path')!.getAttribute('d')!;
  const editor = mountBuildEditor(root, () => String(state.settings.defaultMemoryMib), (frame, instance) => {
    connectEditor(frame, instance, {
      getMemory: () => state.instances.find(item => item.id === instance.id)?.memoryMib ?? null,
      getModUpdateCheck: () => checksModUpdates(state.instances.find(item => item.id === instance.id)),
      setModUpdateCheck: enabled => saveSettings('set_mod_update_check', { id: instance.id, enabled }),
      setMemory: memoryMib => saveSettings('set_instance_memory', { id: instance.id, memoryMib }),
      contentChanged: () => refreshModCount(instance.id),
      library: () => state.instances,
      selectPack: async id => { await update('select_instance', { id }); editor.close(); },
      chooseMinecraft: version => { editor.close(); void openCatalog(version, instance.loader); },
      async importPack(source, project, version) {
        await update('install_catalog_pack', { id: instance.id, source, project, version });
        editor.close();
        root.querySelector<HTMLButtonElement>('.instance-card[aria-pressed=true]')?.focus();
      },
    });
    renderDurations();
  });
  const reload = () => update('library_state', {});
  const showTab = mountTabs(root.querySelector<HTMLElement>('.nav-tabs')!, (panelId) => {
    if (panelId !== 'accounts-panel') cancelPendingLaunch();
    if (panelId === 'accounts-panel' && state) {
      layout.refreshSkins();
      layout.render(state.accounts, state.selectedAccount);
    }
    else layout.stop();
    if (panelId === 'play-panel') editor.syncSettings();
    if (panelId === 'settings-panel' && state && !settings.inert && settingsChanges.hidden) loadSettings();
  });
  const render = mountPlayScreen(root, {
    loadBedrockBanner: async () => {
      const bytes = await invoke<ArrayBuffer>('bedrock_banner');
      return URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
    },
    selectInstance,
    launchBedrock,
    launchInstance: async (id) => {
      if (playing.has(id)) { confirmStop(id); return; }
      const settingsAtClick = savingSettings;
      if (pendingSelection?.id === id) {
        try { await pendingSelection.saved; }
        catch { return; } // The failed selection restores the previous card and reports the error.
      }
      if (settingsAtClick) {
        try { await settingsAtClick; } catch (error) { showError(error); return; }
      }
      if (state.selectedAccount) void launch(id);
      else openAccount(id);
    },
    addVersion: () => { void openCatalog(); },
    openInstanceSettings: (id) => {
      const instance = state.instances.find((item) => item.id === id);
      if (instance) showInstanceSettings(instance);
    },
    openInstanceMenu,
  });

  function showStatus(message?: LaunchStatus) {
    const text = message?.text ?? '';
    if (status.textContent !== text) status.textContent = text;
  }

  function showLaunchStatus(id: string | null) {
    if (bedrock) id = null;
    const message = id ? messages.get(id) : undefined;
    showStatus(bedrock ? { text: bedrockError } : message);
    launchProgress.hidden = !id || !running.has(id) || playing.has(id);
    if (message?.percent === undefined) launchProgress.removeAttribute('value');
    else launchProgress.value = message.percent;
    const files = id && running.has(id) && !playing.has(id) ? fileProgress.get(id)?.list : undefined;
    launchFiles.hidden = !files;
    if (launchFiles.firstElementChild !== (files ?? null)) launchFiles.replaceChildren(...(files ? [files] : []));
  }

  function showError(error: unknown) { showStatus({ text: String(error) }); }

  function selectedId() { return pendingSelection?.id ?? state.selectedInstance; }

  function renderDurations() {
    if (document.hidden) return;
    const records = state.playActivity ?? {};
    const elapsed = (id: string) => playing.has(id) ? performance.now() - playing.get(id)! : 0;
    const duration = (id: string) => (records[id]?.durationMs ?? 0) + elapsed(id);
    const total = Object.values(records).reduce((sum, r) => sum + r.durationMs, 0);
    showDuration(root.querySelector('#demo-total-playtime')!, total + [...playing.keys()].reduce((sum, id) => sum + elapsed(id), 0));
    for (const card of root.querySelectorAll<HTMLElement>('.instance-card')) showDuration(card.querySelector('.demo-card-playtime span')!, duration(card.dataset.instanceId!));
    for (const frame of root.querySelectorAll<HTMLIFrameElement>('.demo-build-editor-frame')) {
      const time = frame.contentDocument?.getElementById('overview-playtime');
      if (time) { time.parentElement!.hidden = false; showDuration(time, duration(frame.dataset.instanceId!)); }
    }
  }

  async function refreshModCount(id: string) {
    const card = root.querySelector(`[data-instance-id="${id}"] .demo-card-chip`);
    if (!card) return;
    modCounts.set(id, null);
    try {
      const files = await invoke<{ enabled: boolean }[]>('content_files', { id, kind: 'mod' });
      if (!card.isConnected) return;
      const n = files.length;
      modCounts.set(id, n);
      const plural = new Intl.PluralRules('ru').select(n);
      card.textContent = `${n} ${plural === 'one' ? 'мод' : plural === 'few' ? 'мода' : 'модов'}`;
      card.removeAttribute('aria-hidden');
    } catch (error) { card.setAttribute('title', String(error)); modCounts.delete(id); }
  }

  function selectInstance(id: string) {
    chooseEdition(false);
    if (id === selectedId()) return;
    const saved = write(() => invoke<LibraryState>('select_instance', { id }));
    pendingSelection = { id, saved };
    display();
    void saved.then(next => {
      if (pendingSelection?.saved === saved) pendingSelection = undefined;
      accept(next);
    }, error => {
      if (pendingSelection?.saved !== saved) return;
      pendingSelection = undefined;
      display();
      showError(error);
    });
  }

  function sortedInstances() {
    const sort = state.settings.instanceSort ?? 'name';
    const activity = state.playActivity ?? {};
    const byName = (a: LibraryInstance, b: LibraryInstance) =>
      a.name.localeCompare(b.name, 'ru', { numeric: true, sensitivity: 'base' });
    return [...state.instances].sort((a, b) => {
      const pinDiff = Number(!!b.pinned) - Number(!!a.pinned);
      if (pinDiff) return pinDiff;
      if (sort === 'lastLaunched') return (activity[b.id]?.lastLaunch ?? 0) - (activity[a.id]?.lastLaunch ?? 0) || byName(a, b);
      if (sort === 'playtime') return (activity[b.id]?.durationMs ?? 0) - (activity[a.id]?.durationMs ?? 0) || byName(a, b);
      return byName(a, b);
    });
  }

  function display() {
    for (const button of editions.querySelectorAll('button')) {
      button.setAttribute('aria-pressed', String((button.dataset.edition === 'bedrock') === bedrock));
    }
    const selected = selectedId();
    const ordered = sortedInstances();
    render({
      ...state,
      selectedInstance: selected,
      bedrock, preview,
      launchBusy: bedrock ? openingBedrock : selected !== null && running.has(selected) && (!playing.has(selected) || stopping.has(selected)),
      instances: ordered.map((instance) => ({
        ...instance,
        bannerUrl: banners.get(instance.id),
        thumbnailUrl: thumbnails.get(instance.id),
      })),
    });
    decorateVersionCards(root, ordered, layout.cardDetails);
    for (const item of ordered) if (item.loader && !modCounts.has(item.id)) void refreshModCount(item.id);
    bedrockVersions.hidden = !bedrock;
    playPanel.dataset.edition = bedrock ? (preview ? 'preview' : 'stable') : 'java';
    for (const button of bedrockVersions.querySelectorAll('button')) {
      button.disabled = openingBedrock;
      button.setAttribute('aria-pressed', String((button.dataset.channel === 'preview') === preview));
    }
    const active = !bedrock && selected && playing.has(selected);
    launchButton.querySelector('span')!.textContent = active ? 'Завершить' : bedrock && openingBedrock ? 'Запуск…' : 'Играть';
    launchButton.querySelector('path')!.setAttribute('d', active ? 'M3 3h10v10H3z' : playIcon);
    renderDurations();
    showLaunchStatus(selected);
  }

  function artworkStore(kind: BannerKind) {
    return kind === 'thumbnail' ? thumbnails : banners;
  }

  function accept(next: LibraryState) {
    const backgroundChanged = state?.settings.minimizeWhenIdle !== next.settings.minimizeWhenIdle;
    state = next;
    if (backgroundChanged) scheduleBackgroundMode(document.hasFocus());
    layout.render(next.accounts, next.selectedAccount);
    const versions = new Map<string, VersionActivity>(next.instances.map(item => [item.versionId, { count: 0 }]));
    for (const record of Object.values(next.playActivity ?? {})) {
      const version = versions.get(record.versionId) ?? { count: 0 };
      version.count += record.launches; version.lastLaunch = Math.max(version.lastLaunch ?? 0, record.lastLaunch);
      versions.set(record.versionId, version);
    }
    renderVersionActivity(root, versions);
    display();
    for (const { id } of state.instances) {
      for (const kind of ['hero', 'thumbnail'] as const) {
        const store = artworkStore(kind);
        if (store.has(id)) continue;
        store.set(id, undefined);
        const loading = () => store.has(id) && store.get(id) === undefined;
        void invoke<ArrayBuffer>('instance_banner', { id, kind }).then((bytes) => {
          // An edit can finish while the initial read is still in flight.
          if (loading()) applyBanner(id, kind, bytes);
        }).catch((error) => {
          if (loading()) showError(error);
        });
      }
    }
  }

  function applyBanner(id: string, kind: BannerKind, bytes?: ArrayBuffer) {
    const store = artworkStore(kind);
    const previous = store.get(id);
    const url = bytes?.byteLength ? URL.createObjectURL(new Blob([bytes])) : null;
    store.set(id, url);
    if (previous || url) display();
    if (previous) URL.revokeObjectURL(previous);
  }

  function clearArtwork(id?: string) {
    for (const store of [banners, thumbnails]) {
      if (id !== undefined) {
        const url = store.get(id);
        if (url) URL.revokeObjectURL(url);
        store.delete(id);
      } else {
        for (const url of store.values()) if (url) URL.revokeObjectURL(url);
        store.clear();
      }
    }
  }

  // Preserve the order of UI edits even when a disk write in another process holds the library lock.
  function write<T>(save: () => Promise<T>) {
    const result = writes.then(save);
    writes = result.then(() => {}, () => {});
    return result;
  }

  function update(command: string, args: Record<string, unknown>) {
    return write(() => invoke<LibraryState>(command, args).then(accept));
  }

  function openInstanceMenu(id: string, button: HTMLElement, event: MouseEvent) {
    menuInstanceId = id;
    const instance = state.instances.find((item) => item.id === id)!;
    menu.querySelector('#instance-menu-title')!.textContent = instance.name;
    pinButton.replaceChildren(createElement(instance.pinned ? PinOff : Pin), instance.pinned ? 'Открепить сборку' : 'Закрепить сборку');
    resetBannerButton.hidden = !banners.get(id);
    resetThumbnailButton.hidden = !thumbnails.get(id);
    for (const action of [removeButton, migrateButton, checkUpdates]) {
      action.disabled = running.has(id);
      action.title = action.disabled ? 'Сначала закройте Minecraft для этой сборки.' : '';
    }
    button.focus({ preventScroll: true });
    menu.showPopover({ source: button });
    menu.querySelector('button')!.focus({ preventScroll: true });
    const { left, bottom } = button.getBoundingClientRect();
    const x = event.clientX || left;
    const y = event.clientY || bottom;
    const { clientWidth, clientHeight } = document.documentElement;
    menu.style.left = `${Math.max(8, Math.min(x, clientWidth - menu.offsetWidth - 8))}px`;
    menu.style.top = `${Math.max(8, Math.min(y, clientHeight - menu.offsetHeight - 8))}px`;
  }

  function onMenuAction(buttonId: string, action: (instance: LibraryInstance) => void) {
    menu.querySelector<HTMLButtonElement>(`#${buttonId}`)!.onclick = () => {
      const instance = state.instances.find(({ id }) => id === menuInstanceId);
      menu.hidePopover();
      if (instance) action(instance);
    };
  }

  function chosenLoader() {
    return catalog.querySelector<HTMLInputElement>('[name=loader]:checked')!.value;
  }

  const loaderVersions = new Map<string, Promise<Set<string>>>();
  const supportedVersions = new Map<string, Set<string>>();
  let catalogMessage = '';
  let loaderMessage = '';
  function showCatalogMessage() {
    catalogInfo.textContent = loaderMessage || catalogMessage;
  }

  function loadLoaderVersions() {
    const loader = chosenLoader();
    loaderMessage = '';
    showCatalogMessage();
    filterVersions(true);
    if (loader === 'vanilla' || supportedVersions.has(loader)) return;
    const request = catalogRequest;
    loaderMessage = `Проверяем совместимость с ${loaderNames[loader as keyof typeof loaderNames]}…`;
    showCatalogMessage();
    let reading = loaderVersions.get(loader);
    if (!reading) {
      reading = invoke<string[]>('loader_game_versions', { loader }).then(ids => {
        const supported = new Set(ids);
        supportedVersions.set(loader, supported);
        return supported;
      }).finally(() => loaderVersions.delete(loader));
      loaderVersions.set(loader, reading);
    }
    const current = () => catalog.open && request === catalogRequest && chosenLoader() === loader;
    void reading.then(() => {
      if (!current()) return;
      loaderMessage = '';
      showCatalogMessage();
      filterVersions(true);
    }, () => {
      if (!current()) return;
      loaderMessage = 'Не удалось получить версии загрузчика. Выберите его ещё раз, чтобы повторить.';
      showCatalogMessage();
    });
  }

  function updateCatalogSubmit() {
    const sameTarget = migrationSource?.versionId === selectedVersion
      && (migrationSource.loader?.kind ?? 'vanilla') === chosenLoader();
    addToLibrary.disabled = !selectedVersion || sameTarget;
  }

  function selectVersion(index: number) {
    const previous = list.querySelector('[aria-selected=true]');
    previous?.setAttribute('aria-selected', 'false');
    const option = list.children.item(index);
    selectedVersion = visibleVersions[index]?.id ?? '';
    name.placeholder = migrationSource?.name ?? selectedVersion;
    if (option) {
      option.setAttribute('aria-selected', 'true');
      list.setAttribute('aria-activedescendant', option.id);
      if (catalog.open) {
        const row = option.getBoundingClientRect();
        const viewport = list.getBoundingClientRect();
        if (row.top < viewport.top) list.scrollTop += row.top - viewport.top - 5;
        if (row.bottom > viewport.bottom) list.scrollTop += row.bottom - viewport.bottom + 5;
      }
    } else {
      list.removeAttribute('aria-activedescendant');
    }
    updateCatalogSubmit();
  }

  function filterVersions(keepSelection = false) {
    const query = search.value.trim().toLowerCase();
    const hiddenKinds = new Set(versionFilters.filter(({ input }) => !input.checked).map(({ kind }) => kind));
    const loader = chosenLoader();
    const supported = supportedVersions.get(loader);
    const found = visibleVersions = versions.filter(({ id, kind }) =>
      (loader === 'vanilla' || supported?.has(id))
      && (!hiddenKinds.has(kind) || id === migrationSource?.versionId) && id.toLowerCase().includes(query));
    list.replaceChildren(...found.map(({ id, kind }, index) => {
      const option = document.createElement('div');
      option.id = `catalog-version-${index}`;
      option.dataset.index = String(index);
      option.dataset.kind = kind;
      option.setAttribute('role', 'option');
      option.setAttribute('aria-selected', 'false');
      const title = document.createElement('strong');
      title.textContent = id;
      const badge = document.createElement('small');
      badge.textContent = kindNames[kind] ?? kind;
      option.append(title, badge);
      return option;
    }));
    emptyList.hidden = !!found.length || !catalogLoaded || (loader !== 'vanilla' && !supported);
    list.hidden = !found.length;
    const previousMatch = found.find(({ id }) => id === selectedVersion);
    const exact = found.find(({ id }) => id.toLowerCase() === query);
    const sourceVersion = found.find(({ id }) => id === migrationSource?.versionId);
    const selected = (keepSelection && previousMatch) || exact || previousMatch || sourceVersion || found[0];
    selectVersion(found.indexOf(selected));
  }

  async function openCatalog(preferredVersion = '', loader?: PlayInstance['loader'], source?: LibraryInstance) {
    const request = ++catalogRequest;
    migrationSource = source;
    versions = source ? [{ id: source.versionId, kind: '' }] : [];
    selectedVersion = '';
    catalogLoaded = false;
    loadCatalogFilters();
    search.value = preferredVersion;
    name.value = '';
    catalog.querySelector('#catalog-title')!.textContent = source ? 'Перенести сборку' : 'Добавить версию';
    catalog.querySelector('#catalog-hint')!.textContent = source
      ? `Создадим копию «${source.name}» с мирами и настройками. Выберите другую версию Minecraft или загрузчик. Моды и их зависимости будут загружены из каталогов.`
      : 'Выберите тип сборки и версию Minecraft.';
    addToLibrary.textContent = source ? 'Создать копию' : 'Добавить';
    importPackTile.hidden = !!source;
    importPackTile.classList.remove('is-active');
    catalogFields.hidden = false;
    catalogImport.hidden = true;
    catalogImportChoices.hidden = false;
    catalogLinkImport.hidden = true;
    catalogPrismImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'false');
    importPrismTile.setAttribute('aria-expanded', 'false');
    addToLibrary.hidden = false;
    catalog.querySelector<HTMLElement>('[data-name-conflict]')!.hidden = true;
    catalog.querySelector<HTMLInputElement>(`[name=loader][value="${loader?.kind ?? 'vanilla'}"]`)!.checked = true;
    catalogMessage = 'Загрузка каталога Mojang…';
    catalog.showModal();
    loadLoaderVersions();
    const current = () => catalog.open && request === catalogRequest;
    function show(result: Catalog, keepSelection = false) {
      if (!current()) return;
      catalogLoaded = true;
      versions = result.versions;
      if (source && !versions.some(({ id }) => id === source.versionId)) versions = [...versions, { id: source.versionId, kind: '' }];
      filterVersions(keepSelection);
      if (catalogForm.inert) return;
      catalogMessage = result.refreshError ? `Сохранённый каталог: ${result.refreshError}` : '';
      showCatalogMessage();
    }
    try {
      const cached = await invoke<Catalog | null>('catalog', { cached: true });
      if (!current()) return;
      if (cached) show(cached);
      if (!cached || cached.refreshDue) show(await invoke<Catalog>('catalog'), !!cached && !!selectedVersion);
    } catch (error) {
      if (current() && !catalogForm.inert) {
        catalogMessage = String(error);
        showCatalogMessage();
      }
    }
  }

  // The catalog tile switches the same dialog to an import picker, so the choice stays where
  // the version list was instead of opening a second window.
  function leaveImport() {
    importPackTile.classList.remove('is-active');
    catalogFields.hidden = false;
    catalogImport.hidden = true;
    catalogImportChoices.hidden = false;
    catalogLinkImport.hidden = true;
    catalogPrismImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'false');
    importPrismTile.setAttribute('aria-expanded', 'false');
    addToLibrary.hidden = false;
    catalog.querySelector('#catalog-title')!.textContent = 'Добавить версию';
    catalog.querySelector('#catalog-hint')!.textContent = 'Выберите тип сборки и версию Minecraft.';
  }
  function showImportChoice() {
    importPackTile.classList.add('is-active');
    catalogFields.hidden = true;
    catalogImport.hidden = false;
    catalogImportChoices.hidden = false;
    catalogLinkImport.hidden = true;
    catalogPrismImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'false');
    importPrismTile.setAttribute('aria-expanded', 'false');
    addToLibrary.hidden = true;
    catalog.querySelector('#catalog-title')!.textContent = 'Импорт';
    catalog.querySelector('#catalog-hint')!.textContent = 'Выберите, откуда перенести сборку. Новая сборка получит собственную игровую папку.';
    catalogInfo.textContent = '';
    catalogImportChoices.querySelector('button')!.focus();
  }
  catalog.querySelectorAll<HTMLInputElement>('[name=loader]').forEach(radio => radio.addEventListener('change', () => {
    if (!catalogImport.hidden) leaveImport();
  }));
  // A click also covers the loader that was already selected before import started,
  // because no change event fires for it.
  catalog.querySelectorAll<HTMLElement>('.loader-option[data-loader]').forEach(option => option.addEventListener('click', () => {
    if (!catalogImport.hidden) leaveImport();
  }));

  function openAccount(id: string) {
    pendingLaunch = id;
    accountStatus.textContent = 'Выберите профиль, войдите через Microsoft или добавьте локальный ник для запуска сборки.';
    showTab('accounts-panel');
    layout.showAccountType('demo-local-panel');
    nickname.focus();
  }

  function cancelPendingLaunch() {
    if (!pendingLaunch) return;
    pendingLaunch = null;
    accountStatus.textContent = '';
  }

  function selectedRadio<T extends string>(group: string, fallback: T): T {
    return (settings.querySelector<HTMLInputElement>(`input[name="${group}"]:checked`)?.value as T | undefined) ?? fallback;
  }

  function loadSettings() {
    defaultMemory.value = String(state.settings.defaultMemoryMib);
    defaultMemory.dispatchEvent(new Event('input'));
    syncOptions.checked = state.settings.syncGameOptions;
    discordRpc.checked = state.settings.discordRpc;
    checkModUpdates.checked = state.settings.checkModUpdates;
    minimizeWhenIdle.checked = state.settings.minimizeWhenIdle;
    settings.querySelector<HTMLInputElement>(`input[name="window-mode"][value="${savedWindowMode()}"]`)!.checked = true;
    settings.querySelector<HTMLInputElement>(`input[name="rename-policy"][value="${state.settings.renamePolicy ?? 'ask'}"]`)!.checked = true;
    settings.querySelector('[role=status]')!.textContent = '';
    settingsChanges.hidden = !appearance.dirty();
  }

  function savedWindowMode() {
    return state.settings.fullscreen == null ? 'game' : state.settings.fullscreen ? 'fullscreen' : 'windowed';
  }

  function checksModUpdates(instance?: LibraryInstance) {
    return instance?.skipModUpdateCheck == null ? state.settings.checkModUpdates : !instance.skipModUpdateCheck;
  }

  function setWebviewBackground(background: boolean) {
    if (background === webviewBackground) return;
    webviewBackground = background;
    void invoke('set_webview_background', { background }).catch(console.error);
  }

  function scheduleBackgroundMode(focused: boolean) {
    window.clearTimeout(idleTimer);
    if (document.hidden) return;
    if (focused) {
      setWebviewBackground(false);
      return;
    }
    idleTimer = window.setTimeout(() => {
      if (document.hasFocus() || document.hidden) return;
      setWebviewBackground(true);
      if (state?.settings.minimizeWhenIdle) void getCurrentWindow().minimize().catch(console.error);
    }, 60_000);
  }
  window.addEventListener('focus', () => scheduleBackgroundMode(true));
  window.addEventListener('blur', () => scheduleBackgroundMode(false));
  document.addEventListener('visibilitychange', () => {
    setWebviewBackground(document.hidden);
    scheduleBackgroundMode(document.hasFocus());
    if (document.hidden) {
      window.clearInterval(timer);
      timer = undefined;
    } else if (state) {
      renderDurations();
      if (playing.size) timer ??= window.setInterval(renderDurations, 1000);
    }
  });

  function settingsEdited() {
    if (!state) return;
    const saved = state.settings;
    settingsChanges.hidden = !appearance.dirty() && defaultMemory.valueAsNumber === saved.defaultMemoryMib && syncOptions.checked === saved.syncGameOptions
      && discordRpc.checked === saved.discordRpc
      && checkModUpdates.checked === saved.checkModUpdates && minimizeWhenIdle.checked === saved.minimizeWhenIdle
      && selectedRadio('window-mode', 'game') === savedWindowMode()
      && selectedRadio('rename-policy', 'ask') === (saved.renamePolicy ?? 'ask');
  }
  settings.addEventListener('input', settingsEdited);
  settings.addEventListener('change', settingsEdited);
  settings.querySelector<HTMLButtonElement>('#discard-settings')!.onclick = async () => {
    settings.inert = true;
    try { await appearance.reset(); loadSettings(); } finally { settings.inert = false; }
  };

  async function saveSettings(command: string, args: Record<string, unknown>, saveAppearance?: () => Promise<void>) {
    const result = write(async () => {
      accept(await invoke<LibraryState>(command, args));
      await saveAppearance?.();
    });
    savingSettings = result;
    try { await result; } finally { if (savingSettings === result) savingSettings = undefined; }
  }

  async function launch(id: string) {
    if (running.has(id)) return;
    running.add(id);
    messages.set(id, { text: 'Подготовка к запуску…' });
    display();
    const onProgress = ({ stage, completed, total, file }: Progress) => {
      const percent = total ? Math.min(100, Math.floor(100 * completed / total)) : undefined;
      messages.set(id, { text: percent === undefined ? stage : `${stage}: ${percent} %`, percent });
      if (!file) fileProgress.delete(id);
      else {
        let files = fileProgress.get(id);
        if (!files) {
          files = downloadRows(document);
          fileProgress.set(id, files);
        }
        files.update(file);
      }
      if (stage === 'Minecraft запущен' && !playing.has(id)) {
        playing.set(id, performance.now());
        if (!document.hidden) timer ??= window.setInterval(renderDurations, 1000);
        display(); void reload().catch(showError);
      }
      if (selectedId() === id) showLaunchStatus(id);
    };
    const progress = new Channel(onProgress);
    try {
      await Promise.all([writes, savingSettings]);
      const instance = state.instances.find(item => item.id === id);
      if (!instance) return;
      if (checksModUpdates(instance)) {
        messages.set(id, { text: 'Проверяем обновления модов…' });
        showLaunchStatus(id);
        const result = await checkAddons(root, instance, onProgress);
        if (result === 'cancel') { messages.delete(id); return; }
        if (result === 'updated') modCounts.delete(id);
      }
      fileProgress.delete(id);
      messages.set(id, { text: 'Подготовка к запуску…' });
      showLaunchStatus(id);
      const repair = await invoke<Report | null>('launch_instance', { id, progress });
      if (repair) {
        playing.delete(id);
        fileProgress.delete(id);
        messages.set(id, { text: 'Несовместимые версии модов' });
        display();
        const choice = await checkAddons(root, instance, undefined, repair);
        if (choice === 'updated') modCounts.delete(id);
        messages.set(id, { text: choice === 'updated'
          ? 'Моды заменены. Запустите Minecraft снова.'
          : `Моды не изменены. ${repair.warnings.join(' ')}` });
      } else {
        messages.set(id, { text: 'Minecraft закрыт.' });
      }
    } catch (error) {
      messages.set(id, { text: String(error) });
    } finally {
      progress.onmessage = () => {};
      fileProgress.delete(id);
      running.delete(id);
      stopping.delete(id);
      playing.delete(id);
      if (!playing.size) { window.clearInterval(timer); timer = undefined; }
      display();
      try { await reload(); } catch (error) { messages.set(id, { text: String(error) }); display(); }
    }
  }

  function confirmStop(id: string) {
    const dialog = stopDialog;
    const session = playing.get(id);
    dialog.returnValue = '';
    dialog.onclose = async () => {
      if (dialog.returnValue !== 'stop' || !playing.has(id) || playing.get(id) !== session) return;
      stopping.add(id); display();
      try { await invoke('stop_instance', { id }); }
      catch (error) { stopping.delete(id); messages.set(id, { text: String(error) }); display(); }
    };
    dialog.showModal();
  }

  function onSubmit(form: HTMLFormElement, save: () => Promise<boolean | void>) {
    const dialog = form.closest('dialog');
    const submit = form.querySelector<HTMLButtonElement>('[type=submit]')!;
    const formStatus = form.querySelector('[role=status]')!;
    if (dialog) {
      dialog.oncancel = (event) => { if (form.inert) event.preventDefault(); };
      form.querySelector<HTMLButtonElement>('[data-close]')!.onclick = () => dialog.close();
    }
    form.onsubmit = async (event) => {
      event.preventDefault();
      if (form.inert || submit.disabled) return;
      form.inert = true;
      try {
        if ((await save()) !== false) dialog?.close();
      } catch (error) {
        formStatus.textContent = error instanceof Error ? error.message : String(error);
      } finally {
        form.inert = false;
      }
    };
  }

  function openInstanceDialog(dialog: HTMLDialogElement, id: string, save: () => Promise<boolean | void>) {
    const form = dialog.querySelector('form')!;
    form.querySelector('[role=status]')!.textContent = '';
    dialog.onclose = () => {
      if (catalog.open) return;
      const card = root.querySelector<HTMLButtonElement>(`button[data-instance-id="${id}"]`);
      const selectedCard = root.querySelector<HTMLButtonElement>('.instance-card[aria-pressed=true]');
      (card ?? selectedCard ?? addButton).focus({ preventScroll: true });
    };
    onSubmit(form, save);
    dialog.showModal();
  }

  search.oninput = () => filterVersions();

  function loadCatalogFilters() {
    const filters = pendingFilters ?? state.settings.filters;
    for (const { key, input } of versionFilters) input.checked = !!filters[key];
  }

  for (const { input } of versionFilters) input.onchange = async () => {
    filterVersions(true);
    const filters = Object.fromEntries(versionFilters.map(({ key, input }) => [key, input.checked])) as Filters;
    pendingFilters = filters;
    try { await update('set_filters', { filters }); }
    catch (error) {
      if (pendingFilters !== filters) return;
      pendingFilters = undefined;
      loadCatalogFilters();
      filterVersions(true);
      if (catalog.open) catalogInfo.textContent = String(error);
    } finally {
      if (pendingFilters === filters) pendingFilters = undefined;
    }
  };
  list.onclick = event => {
    const option = (event.target as Element).closest<HTMLElement>('[role=option]');
    if (!option) return;
    list.focus({ preventScroll: true });
    selectVersion(Number(option.dataset.index));
  };
  list.onkeydown = event => {
    const index = visibleVersions.findIndex(({ id }) => id === selectedVersion);
    const last = visibleVersions.length - 1;
    const next = { ArrowUp: Math.max(0, index - 1), ArrowDown: Math.min(last, index + 1), Home: 0, End: last }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    selectVersion(next);
  };
  const loaderPicker = catalog.querySelector('.loader-picker')!;
  loaderPicker.addEventListener('change', loadLoaderVersions);
  loaderPicker.addEventListener('click', event => {
    if (loaderMessage.startsWith('Не удалось') && (event.target as Element).matches('input[name=loader]:checked')) {
      loadLoaderVersions();
    }
  });
  function nameAction(input: HTMLInputElement, command: string) {
    const form = input.form!;
    const conflict = form.querySelector<HTMLElement>('[data-name-conflict]')!;
    const numbered = conflict.querySelector<HTMLButtonElement>('[data-numbered-name]')!;
    conflict.querySelector<HTMLButtonElement>('[data-edit-name]')!.onclick = () => { input.focus(); input.select(); };
    form.addEventListener('input', () => {
      if (!conflict.hidden) form.querySelector('[role=status]')!.textContent = '';
      conflict.hidden = true;
    });
    return (args: Record<string, unknown>) => write(async () => {
      conflict.hidden = true;
      const result = await invoke<LibraryState | { suggestion: string }>(command, args);
      if ('suggestion' in result) {
        numbered.textContent = `Использовать «${result.suggestion}»`;
        numbered.onclick = () => { input.value = result.suggestion; form.requestSubmit(); };
        conflict.hidden = false;
        throw new Error('Название сборки или её папки уже занято. Выберите предложенное название или введите своё.');
      }
      accept(result);
    });
  }
  const addNamed = nameAction(name, 'add_instance');
  const renameNamed = nameAction(renameName, 'rename_instance');
  onSubmit(catalogForm, async () => {
    const loader = chosenLoader();
    if (addToLibrary.hidden) return false;
    const args = { versionId: selectedVersion, name: name.value.trim() || null, loader: loader === 'vanilla' ? null : loader };
    if (!migrationSource) {
      catalogInfo.textContent = loader === 'vanilla' ? 'Создаём сборку…' : 'Подбираем совместимый загрузчик…';
      await addNamed(args);
      return;
    }
    const id = migrationSource.id;
    const progress = new Channel<Progress>(({ stage, completed, total }) => {
      catalogInfo.textContent = total ? `${stage}: ${completed} из ${total}` : `${stage}…`;
    });
    catalogInfo.textContent = 'Подготавливаем перенос…';
    try {
      const result = await write(async () => {
        const result = await invoke<Migration>('migrate_instance', { id, ...args, progress });
        accept(result.state);
        return result;
      });
      migrationResult.querySelector('#migration-summary')!.textContent = `«${result.instance.name}» · ${versionLabel(result.instance)}. Перенесено модов: ${result.transferred}. Пропущено: ${result.skipped.length}.`;
      const skipped = migrationResult.querySelector<HTMLElement>('#migration-skipped')!;
      skipped.hidden = !result.skipped.length;
      skipped.replaceChildren(...result.skipped.map(({name, reason}) => {
        const item = document.createElement('li');
        item.textContent = `${name} — ${reason}`;
        return item;
      }));
      catalog.close();
      migrationResult.onclose = () => root.querySelector<HTMLButtonElement>(`button[data-instance-id="${result.instance.id}"]`)?.focus();
      migrationResult.showModal();
    } finally { progress.onmessage = () => {}; }
  });
  function resumeLaunch() {
    if (!pendingLaunch || !state.selectedAccount) return;
    const id = pendingLaunch;
    pendingLaunch = null;
    showTab('play-panel');
    root.querySelector<HTMLButtonElement>('#open-play')!.focus();
    void launch(id);
  }
  onSubmit(account, async () => {
    await update('set_nickname', { nickname: nickname.value });
    nickname.value = state.localNickname ?? '';
    accountStatus.textContent = 'Ник сохранён.';
    resumeLaunch();
  });
  elyForm.querySelector<HTMLButtonElement>('#open-ely-skins')!.onclick = () => {
    void invoke('open_ely_skins').catch(error => { elyStatus.textContent = String(error); });
  };
  elyLogin.oninput = () => {
    if (!elyTotpField.hidden) {
      elyTotpField.hidden = true;
      elyTotp.required = false;
      elyTotp.value = '';
    }
  };
  elySubmit.disabled = true;
  elyForm.onsubmit = async event => {
    event.preventDefault();
    if (elyForm.inert || elySubmit.disabled) return;
    elyForm.inert = true;
    elyStatus.textContent = 'Входим в Ely.by…';
    let needsTotpFocus = false;
    try {
      const result = await write(() => invoke<LibraryState | { twoFactorRequired: boolean }>('ely_login', {
        login: elyLogin.value,
        password: elyPassword.value,
        totp: elyTotpField.hidden ? null : elyTotp.value,
      }));
      if ('twoFactorRequired' in result) {
        elyTotpField.hidden = false;
        elyTotp.required = true;
        needsTotpFocus = true;
        elyStatus.textContent = 'На аккаунте включена защита 2FA — введите одноразовый код и повторите вход.';
        return;
      }
      accept(result);
      elyPassword.value = '';
      elyTotp.value = '';
      elyTotp.required = false;
      elyTotpField.hidden = true;
      elyStatus.textContent = 'Профиль Ely.by сохранён и выбран.';
      resumeLaunch();
    } catch (error) {
      elyStatus.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      elyForm.inert = false;
      if (needsTotpFocus) elyTotp.focus();
    }
  };
  async function selectAccount(id: string) {
    try { await update('select_account', { id }); profileStatus.textContent = 'Профиль выбран.'; resumeLaunch(); }
    catch (error) { layout.render(state.accounts, state.selectedAccount); profileStatus.textContent = String(error); }
  }
  function openRemoveAccount(id: string) {
    const account = state.accounts.find(a => a.id === id);
    if (!account) return;
    const form = removeAccountDialog.querySelector('form')!;
    removeAccountDialog.querySelector('#remove-account-name')!.textContent = account.name;
    form.querySelector('[role=status]')!.textContent = '';
    onSubmit(form, async () => {
      await update('remove_account', { id });
      profileStatus.textContent = 'Профиль удалён из лаунчера.';
    });
    removeAccountDialog.showModal();
  }
  const wardrobe = root.querySelector<HTMLButtonElement>('#open-wardrobe')!;
  window.addEventListener('focus', () => {
    if (state && !layout.accountsPanel.hidden) { layout.refreshSkins(); void reload().catch(error => { profileStatus.textContent = String(error); }); }
  });
  wardrobe.onclick = async () => {
    const active = state?.accounts.find(a => a.id === state.selectedAccount);
    if (active?.kind !== 'microsoft') return;
    wardrobe.disabled = true;
    try { await writes; await invoke('open_wardrobe', { id: active.id }); }
    catch (error) { loginStatus.textContent = String(error); }
    finally { wardrobe.disabled = false; }
  };
  function setLoginBusy(busy: boolean) {
    login.disabled = deviceLogin.disabled = busy;
    cancelLogin.hidden = !busy;
  }
  async function signIn(method: 'browser' | 'deviceCode') {
    if (login.disabled) return;
    setLoginBusy(true);
    loginStatus.textContent = method === 'browser' ? 'Завершите вход в открывшемся браузере. Если браузер не открылся, отмените вход и выберите «Войти по коду».' : 'Запрашиваем код Microsoft…';
    const code = new Channel<{ verificationUri: string; userCode: string }>();
    code.onmessage = ({ verificationUri, userCode }) => {
      const shortCode = document.createElement('code');
      shortCode.textContent = userCode;
      const link = document.createElement('a');
      link.href = verificationUri;
      link.textContent = verificationUri;
      link.onclick = event => {
        event.preventDefault();
        void invoke('open_microsoft_verification', { uri: verificationUri })
          .catch(() => link.replaceWith(`${verificationUri} (откройте адрес вручную)`));
      };
      loginStatus.replaceChildren('Код Microsoft: ', shortCode, '. Введите его на ', link, ' с компьютера или телефона.');
    };
    try {
      await invoke('microsoft_login', { method, code });
      await reload();
      loginStatus.textContent = 'Вход выполнен. Профиль сохранён.';
      resumeLaunch();
    } catch (error) { loginStatus.textContent = String(error); }
    finally { code.onmessage = () => {}; setLoginBusy(false); }
  }
  login.onclick = () => { void signIn('browser'); };
  deviceLogin.onclick = () => { void signIn('deviceCode'); };
  setLoginBusy(false);
  cancelLogin.onclick = () => { void invoke('cancel_microsoft_login').catch(error => { loginStatus.textContent = String(error); }); };
  onSubmit(settings, async () => {
    const windowMode = selectedRadio<'game' | 'windowed' | 'fullscreen'>('window-mode', 'game');
    await saveSettings('set_settings', {
      defaultMemoryMib: defaultMemory.valueAsNumber,
      syncGameOptions: syncOptions.checked,
      discordRpc: discordRpc.checked,
      checkModUpdates: checkModUpdates.checked,
      minimizeWhenIdle: minimizeWhenIdle.checked,
      fullscreen: windowMode === 'game' ? null : windowMode === 'fullscreen',
      renamePolicy: selectedRadio('rename-policy', 'ask'),
    }, appearance.save);
    loadSettings();
  });
  instanceSort.onchange = async () => {
    if (!state) return;
    const sort = instanceSort.value as InstanceSort;
    try { await update('set_instance_sort', { instanceSort: sort }); }
    catch (error) {
      if (instanceSort.value !== sort) return;
      instanceSort.value = state.settings.instanceSort ?? 'name';
      showError(error);
    }
  };

  pickDirectory.onclick = async () => {
    pickDirectory.disabled = true;
    try {
      const path = await invoke<string | null>('pick_data_directory');
      if (path) directory.value = path;
    } catch (error) { directoryForm.querySelector('[role=status]')!.textContent = String(error); }
    finally { pickDirectory.disabled = false; }
  };
  onSubmit(directoryForm, () => write(async () => {
    const info = directoryForm.querySelector('[role=status]')!;
    info.textContent = 'Подготавливаем папку данных…';
    await invoke('change_data_directory', { path: directory.value.trim() });
    const [path, next] = await Promise.all([invoke<string>('data_directory'), invoke<LibraryState>('library_state')]);
    clearArtwork();
    messages.clear();
    editor.clear(); modCounts.clear(); layout.clearSkins();
    openLibrary(next);
    directory.value = path;
    info.textContent = `Используется папка: ${path}`;
  }));

  let renameChoice: boolean | undefined;
  function setRenamePromptVisible(visible: boolean) {
    renamePrompt.hidden = renameKeepFolder.hidden = renameWithFolder.hidden = !visible;
    renameSubmit.hidden = visible;
  }
  renameName.addEventListener('input', () => {
    renameChoice = undefined;
    if (!renamePrompt.hidden) setRenamePromptVisible(false);
  });
  renameKeepFolder.onclick = () => {
    renameChoice = false;
    rename.querySelector('form')!.requestSubmit();
  };
  renameWithFolder.onclick = () => {
    renameChoice = true;
    rename.querySelector('form')!.requestSubmit();
  };

  onMenuAction('open-game-folder', ({ id }) => { void invoke('open_game_dir', { id }).catch(showError); });
  onMenuAction('rename-instance', ({ id, name: currentName }) => {
    renameName.value = currentName;
    renameChoice = undefined;
    setRenamePromptVisible(false);
    rename.querySelector<HTMLElement>('[data-name-conflict]')!.hidden = true;
    openInstanceDialog(rename, id, async () => {
      const nextName = renameName.value.trim();
      if (nextName === currentName) return;
      const policy = state.settings.renamePolicy ?? 'ask';
      const renameFolder = policy === 'always' ? true : policy === 'never' ? false : renameChoice;
      if (renameFolder === undefined) {
        setRenamePromptVisible(true);
        queueMicrotask(() => renameWithFolder.focus());
        return false;
      }
      await renameNamed({ id, name: renameName.value, renameFolder });
    });
    renameName.select();
  });
  function chooseInstanceBanner(id: string, kind: BannerKind) {
    bannerFile.onchange = () => {
      const file = bannerFile.files?.[0];
      bannerFile.value = '';
      if (!file) return;
      void write(async () => {
        if (file.size > 16 * 1024 * 1024) throw new Error('Шапка должна быть не больше 16 МиБ');
        const bytes = await file.arrayBuffer();
        await invoke('set_instance_banner', bytes, {
          headers: { 'gmfn-instance-id': id, 'gmfn-banner-kind': kind },
        });
        applyBanner(id, kind, bytes);
      }).catch(showError);
    };
    bannerFile.click();
  }
  function resetInstanceBanner(id: string, kind: BannerKind) {
    void write(async () => {
      await invoke('reset_instance_banner', { id, kind });
      applyBanner(id, kind);
    }).catch(showError);
  }
  onMenuAction('choose-banner', ({ id }) => chooseInstanceBanner(id, 'hero'));
  onMenuAction('reset-banner', ({ id }) => resetInstanceBanner(id, 'hero'));
  onMenuAction('choose-thumbnail', ({ id }) => chooseInstanceBanner(id, 'thumbnail'));
  onMenuAction('reset-thumbnail', ({ id }) => resetInstanceBanner(id, 'thumbnail'));
  onMenuAction('edit-instance-settings', showInstanceSettings);
  onMenuAction('pin-instance', ({ id, pinned }) => { void update('set_instance_pinned', { id, pinned: !pinned }); });
  migrateButton.hidden = false;
  onMenuAction('migrate-instance', (instance) => { void openCatalog('', instance.loader, instance); });
  const sharing = mountSharing(root, (link, localFiles) => update('import_pack', { link, localFiles }), (restoreFocus = true) => {
    catalogLinkImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'false');
    catalog.querySelector('#catalog-title')!.textContent = 'Импорт';
    if (restoreFocus) importLinkTile.focus();
  });
  const prismInfo = catalogPrismImport.querySelector('[role=status]')!;
  const prismProgress = catalogPrismImport.querySelector<HTMLProgressElement>('#prism-import-progress')!;
  const prismCancel = catalogPrismImport.querySelector<HTMLButtonElement>('#prism-import-cancel')!;
  const prismFolder = catalogPrismImport.querySelector<HTMLButtonElement>('#prism-import-folder')!;
  const prismZip = catalogPrismImport.querySelector<HTMLButtonElement>('#prism-import-zip')!;
  const formatBytes = (value: number) => {
    if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} ГиБ`;
    if (value >= 1024 ** 2) return `${Math.round(value / 1024 ** 2)} МиБ`;
    if (value >= 1024) return `${Math.round(value / 1024)} КиБ`;
    return `${value} Б`;
  };
  function openPrism() {
    prismInfo.textContent = '';
    prismProgress.hidden = true;
    prismProgress.removeAttribute('value');
    prismCancel.hidden = true;
    prismFolder.focus();
  }
  let prismBusy = false;
  catalogForm.querySelector<HTMLButtonElement>(':scope > footer [data-close]')!.onclick = () => { if (!prismBusy) catalog.close(); };
  catalog.oncancel = event => { if (prismBusy) event.preventDefault(); };
  catalog.onclose = () => {
    catalogLinkImport.hidden = true;
    catalogPrismImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'false');
    importPrismTile.setAttribute('aria-expanded', 'false');
  };
  // The catalog tile switches to import; the chosen source expands under its own option.
  importPackTile.onclick = () => {
    if (importPackTile.classList.contains('is-active')) leaveImport();
    else showImportChoice();
  };
  importLinkTile.onclick = () => {
    catalogLinkImport.hidden = false;
    catalogPrismImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'true');
    importPrismTile.setAttribute('aria-expanded', 'false');
    catalog.querySelector('#catalog-title')!.textContent = 'Импорт по ссылке';
    sharing.openImport();
  };
  importPrismTile.onclick = () => {
    if (prismBusy) return;
    if (!catalogPrismImport.hidden) {
      catalogPrismImport.hidden = true;
      importPrismTile.setAttribute('aria-expanded', 'false');
      catalog.querySelector('#catalog-title')!.textContent = 'Импорт';
      return;
    }
    catalogPrismImport.hidden = false;
    catalogLinkImport.hidden = true;
    importLinkTile.setAttribute('aria-expanded', 'false');
    importPrismTile.setAttribute('aria-expanded', 'true');
    catalog.querySelector('#catalog-title')!.textContent = 'Импорт из Prism Launcher';
    openPrism();
  };
  prismFolder.onclick = () => { void importPrism(false); };
  prismZip.onclick = () => { void importPrism(true); };
  prismCancel.onclick = () => {
    prismCancel.disabled = true;
    prismInfo.textContent = 'Отменяем импорт и очищаем временные файлы…';
    void invoke('cancel_prism_import').catch(() => {});
  };
  async function importPrism(archive: boolean) {
    prismBusy = true;
    prismFolder.disabled = prismZip.disabled = true;
    prismCancel.disabled = false;
    prismCancel.hidden = true;
    prismProgress.hidden = true;
    prismProgress.removeAttribute('value');
    prismInfo.textContent = archive
      ? 'Выберите ZIP-архив сборки Prism…'
      : 'Выберите папку сборки Prism…';
    const progress = new Channel<{
      stage: string;
      completedFiles: number;
      totalFiles: number;
      completedBytes: number;
      totalBytes: number;
    }>();
    progress.onmessage = event => {
      prismCancel.hidden = false;
      prismProgress.hidden = false;
      if (event.stage === 'prepare') {
        prismProgress.removeAttribute('value');
        prismInfo.textContent = 'Проверяем описание сборки Prism…';
        return;
      }
      if (event.stage === 'scan') {
        prismProgress.removeAttribute('value');
        prismInfo.textContent = event.totalFiles
          ? `Считаем файлы сборки: ${event.totalFiles.toLocaleString('ru-RU')} (${formatBytes(event.totalBytes)})…`
          : 'Считаем файлы сборки…';
        return;
      }
      if (event.stage === 'finish') {
        prismProgress.max = 100;
        prismProgress.value = 100;
        prismInfo.textContent = 'Сохраняем сборку в библиотеку…';
        return;
      }
      const verb = event.stage === 'extract' ? 'Распаковываем архив сборки' : 'Копируем файлы сборки';
      if (event.totalBytes > 0) {
        prismProgress.max = event.totalBytes;
        prismProgress.value = Math.min(event.completedBytes, event.totalBytes);
        const pct = Math.min(100, Math.round((event.completedBytes / event.totalBytes) * 100));
        prismInfo.textContent = `${verb}: ${pct}% · ${event.completedFiles.toLocaleString('ru-RU')} / ${event.totalFiles.toLocaleString('ru-RU')} (${formatBytes(event.completedBytes)} / ${formatBytes(event.totalBytes)})`;
      } else if (event.totalFiles > 0) {
        prismProgress.max = event.totalFiles;
        prismProgress.value = Math.min(event.completedFiles, event.totalFiles);
        prismInfo.textContent = `${verb}: ${event.completedFiles.toLocaleString('ru-RU')} / ${event.totalFiles.toLocaleString('ru-RU')}`;
      } else {
        prismProgress.removeAttribute('value');
        prismInfo.textContent = `${verb}…`;
      }
    };
    try {
      const imported = await write(async () => {
        const next = await invoke<LibraryState | null>('import_prism_instance', { archive, progress });
        if (next) accept(next);
        return next !== null;
      });
      prismInfo.textContent = '';
      if (!imported) return;
      catalogPrismImport.hidden = true;
      catalog.close();
      root.querySelector<HTMLButtonElement>('.instance-card[aria-pressed=true]')?.focus();
    } catch (error) { prismInfo.textContent = String(error); }
    finally {
      prismBusy = false;
      prismProgress.hidden = true;
      prismProgress.removeAttribute('value');
      prismCancel.hidden = true;
      prismCancel.disabled = false;
      prismFolder.disabled = prismZip.disabled = false;
      if (!catalogPrismImport.hidden) (archive ? prismZip : prismFolder).focus();
    }
  }
  onMenuAction('share-instance', ({id}) => { void sharing.share(id); });
  onMenuAction('review-mods', ({id}) => { void sharing.reviewMods(id); });
  onMenuAction('check-content-updates', instance => {
    void checkAddons(root, instance).then(result => {
      if (result === 'updated') return refreshModCount(instance.id);
    }).catch(showError);
  });
  onMenuAction('remove-instance', ({ id, name }) => {
    remove.querySelector('#remove-instance-name')!.textContent = name;
    openInstanceDialog(remove, id, () => write(async () => {
      remove.querySelector('[role=status]')!.textContent = 'Удаляем сборку…';
      const { state: next, cleanupWarning } = await invoke<{ state: LibraryState; cleanupWarning: string | null }>('remove_instance', { id });
      clearArtwork(id);
      messages.delete(id);
      accept(next);
      showStatus({ text: cleanupWarning ?? `Сборка «${name}» удалена.` });
    }));
  });

  async function showInstanceSettings({ id }: LibraryInstance) {
    await writes;
    const instance = state.instances.find(item => item.id === id);
    if (instance) editor.open(instance);
  }

  function openLibrary(next: LibraryState) {
    accept(next);
    instanceSort.value = next.settings.instanceSort ?? 'name';
    nickname.value = next.localNickname ?? '';
    const selected = next.accounts.find(a => a.id === next.selectedAccount);
    layout.showAccountType(`demo-${selected && selected.kind !== 'microsoft' ? 'local' : 'microsoft'}-panel`);
    loadSettings();
    account.querySelector<HTMLButtonElement>('[type=submit]')!.disabled = false;
    elySubmit.disabled = false;
    settings.querySelector<HTMLButtonElement>('[type=submit]')!.disabled = false;
    addButton.disabled = false;
  }

  addButton.disabled = true;
  directory.value = await invoke<string>('data_directory');
  pickDirectory.disabled = directoryForm.querySelector<HTMLButtonElement>('[type=submit]')!.disabled = false;
  try {
    openLibrary(await invoke<LibraryState>('library_state'));
    const startup = await invoke<string | null>('startup_pack_link');
    if (startup) sharing.openImport(startup);
  }
  catch (error) {
    directoryForm.querySelector('[role=status]')!.textContent = String(error);
    showTab('settings-panel');
  }
}
