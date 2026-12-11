import { Channel, invoke } from '@tauri-apps/api/core';
import { mountPlayScreen, type PlayInstance, type PlayState } from './play-screen';
import { mountTabs } from './tabs';
import { mountSharing } from './sharing';
import { mountAppearance } from './appearance';
import { decorateVersionCards } from './launcher-demo/preview';
import { mountDesktopLayout, type Profile } from './profiles';
import { renderVersionActivity, showDuration, type VersionActivity } from './launcher-demo/statistics';
import { mountBuildEditor } from './launcher-demo/build-editor';
import { connectEditor } from './builder/desktop-editor';

type Filters = { snapshots: boolean; betas: boolean; alphas: boolean };
type LibraryInstance = PlayInstance & { memoryMib: number | null };
type LibraryState = Omit<PlayState, 'instances'> & {
  accounts: Profile[];
  playActivity?: Record<string, { versionId: string; launches: number; lastLaunch: number; durationMs: number }>;
  selectedAccount: string | null;
  instances: LibraryInstance[];
  localNickname: string | null;
  settings: { filters: Filters; defaultMemoryMib: number; syncGameOptions: boolean; fullscreen: boolean | null; discordRpc: boolean };
};
type Catalog = { versions: { id: string; kind: string }[]; refreshError: string | null; refreshDue?: boolean };
type Progress = { stage: string; completed: number; total: number };
type LaunchStatus = { text: string; percent?: number };

export async function startDesktop(root: HTMLElement) {
  const appearance = mountAppearance(root);
  const layout = mountDesktopLayout(root, selectAccount);
  const status = root.querySelector<HTMLElement>('#launcher-status')!;
  const launchProgress = root.querySelector<HTMLProgressElement>('#launch-progress')!;
  const catalog = root.querySelector<HTMLDialogElement>('#catalog-dialog')!;
  const account = root.querySelector<HTMLFormElement>('#account-form')!;
  const accountStatus = account.querySelector('[role=status]')!;
  const removeAccount = root.querySelector<HTMLButtonElement>('#remove-account')!;
  const profileStatus = root.querySelector('#profile-status')!;
  const login = root.querySelector<HTMLButtonElement>('#microsoft-login')!;
  const deviceLogin = root.querySelector<HTMLButtonElement>('#device-login')!;
  const cancelLogin = root.querySelector<HTMLButtonElement>('#cancel-login')!;
  const loginStatus = root.querySelector('#login-status')!;
  const settings = root.querySelector<HTMLFormElement>('#settings-form')!;
  const directoryForm = root.querySelector<HTMLFormElement>('#directory-form')!;
  const directory = directoryForm.querySelector<HTMLInputElement>('#data-directory')!;
  const pickDirectory = directoryForm.querySelector<HTMLButtonElement>('#pick-directory')!;
  const windowMode = settings.querySelector<HTMLSelectElement>('#window-mode')!;
  const menu = root.querySelector<HTMLElement>('#instance-menu')!;
  const rename = root.querySelector<HTMLDialogElement>('#rename-dialog')!;
  const remove = root.querySelector<HTMLDialogElement>('#remove-instance-dialog')!;
  const removeButton = menu.querySelector<HTMLButtonElement>('#remove-instance')!;
  const search = catalog.querySelector<HTMLInputElement>('#version-search')!;
  const list = catalog.querySelector<HTMLSelectElement>('#versions')!;
  const addToLibrary = catalog.querySelector<HTMLButtonElement>('[type=submit]')!;
  const name = catalog.querySelector<HTMLInputElement>('#build-name')!;
  const nickname = account.querySelector<HTMLInputElement>('#nickname')!;
  const defaultMemory = settings.querySelector<HTMLInputElement>('#default-memory')!;
  const syncOptions = settings.querySelector<HTMLInputElement>('#sync-game-options')!;
  const discordRpc = settings.querySelector<HTMLInputElement>('#discord-rpc')!;
  const settingsChanges = settings.querySelector<HTMLElement>('#settings-changes')!;
  const renameName = rename.querySelector<HTMLInputElement>('#rename-name')!;
  const bannerFile = root.querySelector<HTMLInputElement>('#banner-file')!;
  const addButton = root.querySelector<HTMLButtonElement>('#add-version')!;
  const filterNames = ['snapshots', 'betas', 'alphas'] as const;
  const kindNames: Record<string, string> = { release: 'релиз', snapshot: 'снапшот', old_beta: 'бета', old_alpha: 'альфа' };

  let state: LibraryState;
  let pendingSelection: { id: string; saved: Promise<LibraryState> } | undefined;
  let versions: Catalog['versions'] = [];
  let catalogRequest = 0;
  let pendingLaunch: string | null = null;
  let menuInstanceId: string;
  let writes = Promise.resolve();
  let savingSettings: Promise<void> | undefined;
  const running = new Set<string>();
  const messages = new Map<string, LaunchStatus>();
  const banners = new Map<string, string | null | undefined>();
  const playing = new Map<string, number>();
  const stopping = new Set<string>();
  const modCounts = new Map<string, number | null>();
  let timer: number | undefined;
  const launchButton = root.querySelector<HTMLButtonElement>('#launch-button')!;
  const playIcon = launchButton.querySelector('path')!.getAttribute('d')!;
  const editor = mountBuildEditor(root, () => String(state.settings.defaultMemoryMib), (frame, instance) => {
    connectEditor(frame, instance, {
      getMemory: () => state.instances.find(item => item.id === instance.id)?.memoryMib ?? null,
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
    selectInstance,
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
    const message = id ? messages.get(id) : undefined;
    showStatus(message);
    launchProgress.hidden = !id || !running.has(id) || playing.has(id);
    if (message?.percent === undefined) launchProgress.removeAttribute('value');
    else launchProgress.value = message.percent;
  }

  function showError(error: unknown) { showStatus({ text: String(error) }); }

  function selectedId() { return pendingSelection?.id ?? state.selectedInstance; }

  function renderDurations() {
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

  function display() {
    const selected = selectedId();
    render({
      ...state,
      selectedInstance: selected,
      launchBusy: selected !== null && running.has(selected) && (!playing.has(selected) || stopping.has(selected)),
      instances: state.instances.map((instance) => ({ ...instance, bannerUrl: banners.get(instance.id) })),
    });
    decorateVersionCards(root, state.instances, layout.cardDetails);
    for (const item of state.instances) if (item.loader && !modCounts.has(item.id)) void refreshModCount(item.id);
    const active = selected && playing.has(selected);
    launchButton.querySelector('span')!.textContent = active ? 'Завершить' : 'Играть';
    launchButton.querySelector('path')!.setAttribute('d', active ? 'M3 3h10v10H3z' : playIcon);
    renderDurations();
    showLaunchStatus(selected);
  }

  function accept(next: LibraryState) {
    state = next;
    layout.render(next.accounts, next.selectedAccount);
    const versions = new Map<string, VersionActivity>(next.instances.map(item => [item.versionId, { count: 0 }]));
    for (const record of Object.values(next.playActivity ?? {})) {
      const version = versions.get(record.versionId) ?? { count: 0 };
      version.count += record.launches; version.lastLaunch = Math.max(version.lastLaunch ?? 0, record.lastLaunch);
      versions.set(record.versionId, version);
    }
    renderVersionActivity(root, versions);
    removeAccount.disabled = !state.selectedAccount;
    removeAccount.textContent = 'Удалить профиль';
    display();
    for (const { id } of state.instances) {
      if (banners.has(id)) continue;
      banners.set(id, undefined);
      const loading = () => banners.has(id) && banners.get(id) === undefined;
      void invoke<ArrayBuffer>('instance_banner', { id }).then((bytes) => {
        // An edit can finish while the initial read is still in flight.
        if (loading()) applyBanner(id, bytes);
      }).catch((error) => {
        if (loading()) showError(error);
      });
    }
  }

  function applyBanner(id: string, bytes?: ArrayBuffer) {
    const previous = banners.get(id);
    const url = bytes?.byteLength ? URL.createObjectURL(new Blob([bytes])) : null;
    banners.set(id, url);
    if (previous || url) display();
    if (previous) URL.revokeObjectURL(previous);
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

  function openInstanceMenu(id: string, button: HTMLButtonElement, event: MouseEvent) {
    menuInstanceId = id;
    menu.querySelector('#instance-menu-title')!.textContent = state.instances.find((instance) => instance.id === id)!.name;
    removeButton.disabled = running.has(id);
    removeButton.title = removeButton.disabled ? 'Сначала закройте Minecraft для этой сборки.' : '';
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

  function filterVersions(keepSelection = false) {
    const query = search.value.trim().toLowerCase();
    const previous = list.value;
    const found = versions.filter(({ id }) => id.toLowerCase().includes(query));
    list.replaceChildren(...found.map(({ id, kind }) => new Option(`${id} · ${kindNames[kind] ?? kind}`, id)));
    const previousMatch = found.find(({ id }) => id === previous);
    const exact = found.find(({ id }) => id.toLowerCase() === query);
    const selected = (keepSelection && previousMatch) || exact || previousMatch || found[0];
    list.value = selected?.id ?? '';
    addToLibrary.disabled = !list.value;
  }

  async function openCatalog(preferredVersion = '', loader?: PlayInstance['loader']) {
    const request = ++catalogRequest;
    versions = [];
    search.value = preferredVersion;
    name.value = '';
    catalog.querySelector<HTMLElement>('[data-name-conflict]')!.hidden = true;
    catalog.querySelector<HTMLInputElement>(`[name=loader][value="${loader?.kind ?? 'vanilla'}"]`)!.checked = true;
    filterVersions();
    const info = catalog.querySelector('[role=status]')!;
    info.textContent = 'Загрузка каталога Mojang…';
    catalog.showModal();
    function show(result: Catalog, keepSelection = false) {
      if (!catalog.open || request !== catalogRequest) return;
      versions = result.versions;
      filterVersions(keepSelection);
      info.textContent = result.refreshError ? `Сохранённый каталог: ${result.refreshError}` : '';
      if (preferredVersion && search.value === preferredVersion && list.value !== preferredVersion && !keepSelection) {
        list.selectedIndex = -1;
        addToLibrary.disabled = true;
        info.textContent = `Версия ${preferredVersion} недоступна с текущими фильтрами каталога. Выберите другую версию или измените фильтры в настройках.`;
      }
    }
    try {
      const cached = await invoke<Catalog | null>('catalog', { cached: true });
      if (!catalog.open || request !== catalogRequest) return;
      if (cached) show(cached);
      if (!cached || cached.refreshDue) show(await invoke<Catalog>('catalog'), !!cached && list.selectedIndex >= 0);
    } catch (error) {
      if (request === catalogRequest) info.textContent = String(error);
    }
  }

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

  function loadSettings() {
    for (const key of filterNames) settings.querySelector<HTMLInputElement>(`#${key}`)!.checked = state.settings.filters[key];
    defaultMemory.value = String(state.settings.defaultMemoryMib);
    defaultMemory.dispatchEvent(new Event('input'));
    syncOptions.checked = state.settings.syncGameOptions;
    discordRpc.checked = state.settings.discordRpc;
    windowMode.value = state.settings.fullscreen == null ? 'game' : state.settings.fullscreen ? 'fullscreen' : 'windowed';
    settings.querySelector('[role=status]')!.textContent = '';
    settingsChanges.hidden = !appearance.dirty();
  }

  function settingsEdited() {
    if (!state) return;
    const saved = state.settings;
    settingsChanges.hidden = !appearance.dirty() && defaultMemory.valueAsNumber === saved.defaultMemoryMib && syncOptions.checked === saved.syncGameOptions
      && discordRpc.checked === saved.discordRpc
      && windowMode.value === (saved.fullscreen == null ? 'game' : saved.fullscreen ? 'fullscreen' : 'windowed')
      && filterNames.every(key => settings.querySelector<HTMLInputElement>(`#${key}`)!.checked === !!saved.filters[key]);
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
    const progress = new Channel<Progress>();
    progress.onmessage = ({ stage, completed, total }) => {
      const percent = total ? Math.min(100, Math.floor(100 * completed / total)) : undefined;
      messages.set(id, { text: percent === undefined ? stage : `${stage}: ${percent} %`, percent });
      if (stage === 'Minecraft запущен' && !playing.has(id)) {
        playing.set(id, performance.now());
        timer ??= window.setInterval(renderDurations, 1000);
        display(); void reload().catch(showError);
      }
      if (selectedId() === id) showLaunchStatus(id);
    };
    try {
      await Promise.all([writes, savingSettings]);
      await invoke('launch_instance', { id, progress });
      messages.set(id, { text: 'Minecraft закрыт.' });
    } catch (error) {
      messages.set(id, { text: String(error) });
    } finally {
      progress.onmessage = () => {};
      running.delete(id);
      stopping.delete(id);
      playing.delete(id);
      if (!playing.size) { window.clearInterval(timer); timer = undefined; }
      display();
      try { await reload(); } catch (error) { messages.set(id, { text: String(error) }); display(); }
    }
  }

  function confirmStop(id: string) {
    const dialog = root.querySelector<HTMLDialogElement>('#stop-dialog')!;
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

  function onSubmit(form: HTMLFormElement, save: () => Promise<void>) {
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
        await save();
        dialog?.close();
      } catch (error) {
        formStatus.textContent = error instanceof Error ? error.message : String(error);
      } finally {
        form.inert = false;
      }
    };
  }

  function openInstanceDialog(dialog: HTMLDialogElement, id: string, save: () => Promise<void>) {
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
  list.onchange = () => { addToLibrary.disabled = !list.value; };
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
  onSubmit(catalog.querySelector('form')!, async () => {
    const loader = catalog.querySelector<HTMLInputElement>('[name=loader]:checked')!.value;
    catalog.querySelector('[role=status]')!.textContent = loader === 'vanilla' ? 'Создаём сборку…' : 'Подбираем совместимый загрузчик…';
    await addNamed({ versionId: list.value, name: name.value.trim() || null, loader: loader === 'vanilla' ? null : loader });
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
  async function selectAccount(id: string) {
    try { await update('select_account', { id }); profileStatus.textContent = 'Профиль выбран.'; resumeLaunch(); }
    catch (error) { layout.render(state.accounts, state.selectedAccount); profileStatus.textContent = String(error); }
  }
  removeAccount.onclick = async () => {
    const id = state.selectedAccount;
    if (!id) return;
    const name = state.accounts.find(a => a.id === id)!.name;
    if (removeAccount.textContent !== `Удалить ${name}?`) { removeAccount.textContent = `Удалить ${name}?`; return; }
    try { await update('remove_account', { id }); profileStatus.textContent = 'Профиль удалён из лаунчера.'; }
    catch (error) { profileStatus.textContent = String(error); }
  };
  const wardrobe = root.querySelector<HTMLButtonElement>('#open-wardrobe')!;
  window.addEventListener('focus', () => {
    if (state && !layout.accountsPanel.hidden) { layout.refreshSkins(); void reload().catch(error => { profileStatus.textContent = String(error); }); }
  });
  wardrobe.onclick = async () => {
    wardrobe.disabled = true;
    try { await writes; await invoke('open_wardrobe', { id: state?.selectedAccount ?? null }); }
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
    await saveSettings('set_settings', {
      filters: Object.fromEntries(filterNames.map((key) => [key, settings.querySelector<HTMLInputElement>(`#${key}`)!.checked])),
      defaultMemoryMib: defaultMemory.valueAsNumber,
      syncGameOptions: syncOptions.checked,
      discordRpc: discordRpc.checked,
      fullscreen: windowMode.value === 'game' ? null : windowMode.value === 'fullscreen',
    }, appearance.save);
    loadSettings();
  });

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
    for (const url of banners.values()) if (url) URL.revokeObjectURL(url);
    banners.clear();
    messages.clear();
    editor.clear(); modCounts.clear(); layout.clearSkins();
    openLibrary(next);
    directory.value = path;
    info.textContent = `Используется папка: ${path}`;
  }));

  onMenuAction('open-game-folder', ({ id }) => { void invoke('open_game_dir', { id }).catch(showError); });
  onMenuAction('rename-instance', ({ id, name }) => {
    renameName.value = name;
    rename.querySelector<HTMLElement>('[data-name-conflict]')!.hidden = true;
    openInstanceDialog(rename, id, () => renameNamed({ id, name: renameName.value }));
    renameName.select();
  });
  onMenuAction('choose-banner', ({ id }) => {
    bannerFile.onchange = () => {
      const file = bannerFile.files?.[0];
      bannerFile.value = '';
      if (!file) return;
      void write(async () => {
        if (file.size > 16 * 1024 * 1024) throw new Error('Шапка должна быть не больше 16 МиБ');
        const bytes = await file.arrayBuffer();
        await invoke('set_instance_banner', bytes, { headers: { 'gmfn-instance-id': id } });
        applyBanner(id, bytes);
      }).catch(showError);
    };
    bannerFile.click();
  });
  onMenuAction('reset-banner', ({ id }) => {
    void write(async () => {
      await invoke('reset_instance_banner', { id });
      applyBanner(id);
    }).catch(showError);
  });
  onMenuAction('edit-instance-settings', showInstanceSettings);
  const sharing = mountSharing(root, (link, localFiles) => update('import_pack', { link, localFiles }));
  onMenuAction('share-instance', ({id}) => { void sharing.share(id); });
  onMenuAction('review-mods', ({id}) => { void sharing.reviewMods(id); });
  onMenuAction('remove-instance', ({ id, name }) => {
    remove.querySelector('#remove-instance-name')!.textContent = name;
    openInstanceDialog(remove, id, () => write(async () => {
      remove.querySelector('[role=status]')!.textContent = 'Удаляем сборку…';
      const { state: next, cleanupWarning } = await invoke<{ state: LibraryState; cleanupWarning: string | null }>('remove_instance', { id });
      const banner = banners.get(id);
      if (banner) URL.revokeObjectURL(banner);
      banners.delete(id);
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
    nickname.value = next.localNickname ?? '';
    const selected = next.accounts.find(a => a.id === next.selectedAccount);
    layout.showAccountType(`demo-${selected?.kind ?? 'microsoft'}-panel`);
    loadSettings();
    account.querySelector<HTMLButtonElement>('[type=submit]')!.disabled = false;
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
