/// <reference types="vite/client" />

import { demoLibrary } from './demo-data';
import { mountPlayScreen, type PlayInstance, type PlayState } from './play-screen';
import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { mountAppearance } from './appearance';
import { startDesktop } from './desktop';
import { mountTabs } from './tabs';
import { mountToTop } from './to-top';
import { mountBuilderPreview } from './builder/settings';

const root = document.querySelector<HTMLElement>('#play-screen')!;
const status = root.querySelector('#launcher-status')!;
for (const card of root.querySelectorAll('.memory-card')) mountMemorySlider(card);

if (isTauri()) {
  mountWindowControls();
  void startDesktop(root).catch((error) => { status.textContent = String(error); });
} else {
  const appearance = mountAppearance(root);
  mountToTop(root);
  const form = root.querySelector<HTMLFormElement>('#settings-form')!;
  const changes = form.querySelector<HTMLElement>('#settings-changes')!;
  const gameFields = Array.from(form.querySelectorAll<HTMLInputElement>('.memory-value input, #sync-game-options, #discord-rpc, #check-mod-updates, #minimize-when-idle, input[name="window-mode"], input[name="rename-policy"]'));
  const memoryIndex = gameFields.indexOf(form.querySelector<HTMLInputElement>('#default-memory')!);
  const isCheckable = (field: HTMLInputElement) => field.type === 'checkbox' || field.type === 'radio';
  const fieldValue = (field: HTMLInputElement) => isCheckable(field) ? String(field.checked) : field.value;
  let saved = gameFields.map(fieldValue);
  function dirty() { changes.hidden = !appearance.dirty() && gameFields.every((f, i) => fieldValue(f) === saved[i]); }
  form.addEventListener('input', dirty);
  form.addEventListener('change', dirty);
  form.querySelector<HTMLButtonElement>('#discard-settings')!.onclick = async () => {
    await appearance.reset();
    gameFields.forEach((f, i) => {
      if (isCheckable(f)) f.checked = saved[i] === 'true';
      else f.value = saved[i];
      f.dispatchEvent(new Event('input'));
    });
    dirty();
  };
  form.querySelector<HTMLButtonElement>('[type=submit]')!.disabled = false;
  form.onsubmit = async event => {
    event.preventDefault();
    try { await appearance.save(); saved = gameFields.map(fieldValue); dirty(); }
    catch (error) { form.querySelector('[role=status]')!.textContent = String(error); }
  };
  document.documentElement.classList.add('preview');
  const controls = root.querySelector<HTMLElement>('#window-controls')!;
  for (const button of controls.querySelectorAll('button')) button.disabled = true;
  controls.hidden = false;
  root.querySelector('#login-status')!.textContent = 'Вход через Microsoft доступен в настольном лаунчере.';
  const directoryForm = root.querySelector<HTMLFormElement>('#directory-form')!;
  directoryForm.querySelector('input')!.disabled = true;
  directoryForm.querySelector('[role=status]')!.textContent = 'Папка данных выбирается в настольном лаунчере.';
  root.querySelector<HTMLButtonElement>('#open-wardrobe')!.onclick = () => { window.open('./wardrobe.html', 'gmfn-wardrobe', 'popup,width=860,height=680'); };
  const account = root.querySelector<HTMLFormElement>('#account-form')!;
  account.querySelector<HTMLButtonElement>('[type=submit]')!.disabled = false;
  account.onsubmit = event => { event.preventDefault(); account.querySelector('[role=status]')!.textContent = 'Изменения не сохраняются в браузере.'; };
  const params = new URLSearchParams(location.search);
  if (import.meta.env.DEV && params.has('seasonal-preview')) {
    (await import('./launcher-demo/valley')).mountValley(root);
  }
  const empty = params.get('empty') === '1';
  let state: PlayState = empty ? { instances: [], selectedInstance: null } : demoLibrary;
  const preview = () => { status.textContent = 'Каталог версий и запуск Minecraft доступны в настольном лаунчере.'; };
  let launchInstance: (id: string) => void = preview;
  let refreshLibrary = () => {};
  function addImportedInstance(instance: PlayInstance) {
    state = { instances: [...state.instances, instance], selectedInstance: instance.id };
    render(state);
    refreshLibrary();
  }
  const editor = import.meta.env.DEV
    ? (await import('./launcher-demo/build-editor')).mountBuildEditor(root, () => saved[memoryIndex])
    : undefined;
  const sharing = import.meta.env.DEV
    ? await import('./launcher-demo/sharing').then(({ mountDemoSharing }) => mountDemoSharing(root, () => state.instances, addImportedInstance))
    : undefined;
  if (sharing?.instances.length) {
    state = { instances: [...state.instances, ...sharing.instances], selectedInstance: state.selectedInstance ?? sharing.instances[0].id };
  }
  const openInstanceSettings = mountBuilderPreview(root, () => state, params.get('builder') === '1', editor?.open, sharing?.share);
  const render = mountPlayScreen(root, {
    selectInstance(id) { state = { ...state, selectedInstance: id }; render(state); },
    launchInstance: import.meta.env.DEV ? id => launchInstance(id) : preview,
    addVersion: sharing?.openCatalog ?? preview,
    openInstanceSettings,
  });
  render(state);

  const demo = import.meta.env.DEV
    ? await import('./launcher-demo/preview').then(({ mountLauncherDemo }) => mountLauncherDemo(root, () => state.instances)).catch(console.error)
    : undefined;
  if (demo) {
    launchInstance = demo.launchInstance;
    refreshLibrary = demo.refreshLibrary;
  }
  const showTab = mountTabs(root.querySelector<HTMLElement>('.nav-tabs')!, panelId => {
    demo?.showTab(panelId);
    if (panelId === 'play-panel') editor?.syncSettings();
  });
  const tab = params.get('tab');
  if (demo && (tab === 'settings' || tab === 'accounts')) showTab(`${tab}-panel`);
}

function mountMemorySlider(card: Element) {
  const slider = card.querySelector<HTMLInputElement>('.memory-slider')!;
  const memory = card.querySelector<HTMLInputElement>('.memory-value input')!;
  const min = Number(slider.min);
  const max = Number(slider.max);
  const step = Number(slider.step);
  const highestStep = Math.floor(Number(memory.max) / step) * step;

  function fillTrack() {
    const low = Number(slider.min);
    const fill = 100 * (slider.valueAsNumber - low) / (Number(slider.max) - low);
    slider.style.setProperty('--memory-fill', `${fill}%`);
  }

  function syncSlider() {
    if (!memory.validity.valid) return;
    const value = memory.valueAsNumber;
    // Keep earlier exact limits; only the slider uses multiples of its step.
    slider.min = String(Math.min(min, Math.max(step, Math.floor(value / step) * step)));
    slider.max = String(Math.min(highestStep, Math.max(max, Math.ceil(value / step) * step)));
    slider.value = String(value);
    fillTrack();
  }

  slider.addEventListener('input', () => {
    memory.value = slider.value;
    fillTrack();
  });
  memory.addEventListener('input', syncSlider);
  syncSlider();
}

function mountWindowControls() {
  const appWindow = getCurrentWindow();
  const minimize = root.querySelector<HTMLButtonElement>('#minimize-window')!;
  const maximize = root.querySelector<HTMLButtonElement>('#maximize-window')!;
  const close = root.querySelector<HTMLButtonElement>('#close-window')!;

  async function syncMaximized() {
    const maximized = await appWindow.isMaximized();
    document.documentElement.classList.toggle('maximized', maximized);
    maximize.title = maximized ? 'Восстановить' : 'Развернуть';
    maximize.setAttribute('aria-label', maximize.title);
  }

  minimize.onclick = () => { void appWindow.minimize().catch(console.error); };
  maximize.onclick = () => { void appWindow.toggleMaximize().catch(console.error); };
  close.onclick = () => { void appWindow.close().catch(console.error); };
  void appWindow.onResized(() => { void syncMaximized().catch(console.error); }).catch(console.error);
  void syncMaximized().catch(console.error);
  root.querySelector<HTMLElement>('#window-controls')!.hidden = false;
}
