import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { SkinViewer } from 'skinview3d';
import { watchInterfaceFont } from './fonts';
import { drawFlatSkin, type DemoSkin } from './launcher-demo/skin-preview';
import { cachedMicrosoftSkin, publicMicrosoftSkin, refreshMicrosoftSkin } from './microsoft-skin';

watchInterfaceFont();

type Account = { id: string; kind: 'local' | 'ely' | 'microsoft'; name: string; skin: string | null };
type Skin = { id: string; name: string; model: 'classic' | 'slim' };
export type Wardrobe = { account: Account | null; skins: Skin[] };
type Texture = { id: string; url: string; state: string; variant: string | null; alias: string | null };
export type Appearance = { skins: Texture[]; capes: Texture[] };

const desktop = isTauri();
const demo = import.meta.env.DEV && !desktop && new URLSearchParams(location.search).has('demoAccount')
  ? (await import('./launcher-demo/wardrobe')).connectDemoWardrobe()
  : undefined;
const target = desktop ? getCurrentWindow().label.slice('wardrobe-'.length) : 'preview';
const accountId = demo?.id ?? (target === 'preview' ? null : target);
const run = demo?.request ?? invoke;
const baseSkin = { classic: new URL('./launcher-demo/steve.png', import.meta.url).href, slim: new URL('./launcher-demo/alex.png', import.meta.url).href };
const wings = new URL('../assets/preview-wings.svg', import.meta.url).href;
// Rust still returns these built-in skins; the gallery only shows imports.
const builtInSkins = new Set(['624281fe-d44d-43a6-a04e-0168051ed8e1', 'b96cced4-61cc-4848-a3c3-c0db04144721']);

const gallery = document.querySelector<HTMLElement>('#saved-skins')!;
const emptyGallery = document.querySelector<HTMLElement>('#empty-skins')!;
const skinCard = document.querySelector<HTMLTemplateElement>('#skin-card')!;
const currentSkin = document.querySelector<HTMLButtonElement>('#current-skin')!;
const fallbackSkin = document.querySelector<HTMLButtonElement>('#fallback-skin')!;
const removeDialog = document.querySelector<HTMLDialogElement>('#remove-skin-dialog')!;
const removeName = document.querySelector('#remove-skin-name')!;
const confirmRemoval = document.querySelector<HTMLButtonElement>('#confirm-skin-removal')!;
const capes = document.querySelector<HTMLSelectElement>('#capes')!;
const model = document.querySelector<HTMLSelectElement>('#skin-model')!;
const file = document.querySelector<HTMLInputElement>('#skin-file')!;
const elytra = document.querySelector<HTMLInputElement>('#show-elytra')!;
const status = document.querySelector<HTMLElement>('#wardrobe-status')!;
const previewStatus = document.querySelector<HTMLElement>('#preview-status')!;
const applySkin = document.querySelector<HTMLButtonElement>('#apply-skin')!;
const applyCape = document.querySelector<HTMLButtonElement>('#apply-cape')!;
const refreshAppearance = document.querySelector<HTMLButtonElement>('#refresh-appearance')!;
const cache = new Map<string, Promise<HTMLImageElement>>();
let wardrobe: Wardrobe = { account: null, skins: [] };
let appearance: Appearance | undefined;
let onlineSkin: DemoSkin | undefined;
let pendingRemoval: Skin | undefined;
let selected = '';
let viewer: SkinViewer | null | undefined;
let frame = 0;
let read = 0;
let appearanceRequest = 0;
let busy = false;
let loaded = false;

async function image(url: string) {
  const img = new Image();
  img.src = url;
  await img.decode();
  return img;
}

function texture(key: string, command?: 'skin_bytes' | 'minecraft_texture') {
  const cached = cache.get(key);
  if (cached) return cached;
  const load = async () => {
    if (!command || (demo && command === 'minecraft_texture')) return image(key);
    if (demo) return image(demo.skinUrl(key));
    const args = command === 'skin_bytes' ? { id: key } : { url: key };
    const bytes = await invoke<ArrayBuffer>(command, args);
    const url = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
    try { return await image(url); } finally { URL.revokeObjectURL(url); }
  };
  const loaded = load().catch(error => { cache.delete(key); throw error; });
  if (cache.size >= 32) cache.delete(cache.keys().next().value!);
  cache.set(key, loaded);
  return loaded;
}

function skinImage(id: string) {
  if (id === 'current') {
    if (demo) {
      const active = appearance?.skins.find(s => s.state === 'ACTIVE');
      if (active) return texture(active.url, 'minecraft_texture');
    } else if (onlineSkin) return Promise.resolve(onlineSkin.image);
  } else if (id) return texture(id, 'skin_bytes');
  return texture(demo?.baseUrl(model.value) ?? baseSkin[model.value === 'slim' ? 'slim' : 'classic']);
}

async function draw() {
  const request = ++frame;
  const cape = appearance?.capes.find(c => c.id === capes.value);
  const backEquipment = elytra.checked ? 'elytra' : 'cape';
  try {
    const skin = await skinImage(selected);
    if (request !== frame) return;
    const active = demo ? appearance?.skins.find(s => s.state === 'ACTIVE') : undefined;
    const currentModel = demo ? active?.variant : onlineSkin?.model;
    const variant = selected === 'current' ? currentModel : wardrobe.skins.find(s => s.id === selected)?.model;
    const slim = (variant?.toLowerCase() ?? model.value) === 'slim';
    const canvas = document.querySelector<HTMLCanvasElement>('#skin-preview')!;
    if (viewer === undefined) {
      try {
        viewer = new SkinViewer({ canvas, width: 240, height: 280, zoom: 0.85 });
        viewer.playerObject.rotation.y = elytra.checked ? Math.PI : -0.25;
      } catch {
        viewer = null;
        canvas.hidden = true;
        document.querySelector<HTMLButtonElement>('#turn-model')!.disabled = true;
        const flat = document.createElement('canvas');
        flat.id = 'flat-preview'; flat.width = 28; flat.height = 36; flat.style.height = '260px'; flat.style.imageRendering = 'pixelated';
        canvas.after(flat);
      }
    }
    if (!viewer) {
      drawFlatSkin(document.querySelector('#flat-preview')!, { image: skin, model: slim ? 'slim' : 'classic' });
      previewStatus.textContent = 'Доступна фронтальная примерка.';
      return;
    }
    viewer.loadSkin(skin, { model: slim ? 'slim' : 'default' });
    previewStatus.textContent = selected === 'current' && !active && !onlineSkin ? 'Показан манекен: активная текстура аккаунта пока недоступна.' : '';
    const back = cape ? await texture(cape.url, 'minecraft_texture') : elytra.checked ? await texture(wings) : null;
    if (request !== frame) return;
    if (back) viewer.loadCape(back, { backEquipment });
    else viewer.loadCape(null);
  } catch (error) { if (request === frame) previewStatus.textContent = `Не удалось показать модель: ${error}`; }
}

function controls() {
  gallery.inert = busy;
  file.disabled = model.disabled = busy || (!desktop && !demo);
  const online = wardrobe.account?.kind === 'microsoft';
  applySkin.disabled = busy || !online || selected === 'current';
  capes.disabled = applyCape.disabled = busy || !wardrobe.account || !appearance?.capes.length;
  refreshAppearance.disabled = busy || !!profileRefresh || wardrobe.account?.kind !== 'microsoft';
  currentSkin.disabled = fallbackSkin.disabled = busy;
  currentSkin.setAttribute('aria-pressed', String(!currentSkin.hidden && selected === currentSkin.value));
  fallbackSkin.setAttribute('aria-pressed', String(!selected));
  for (const button of gallery.querySelectorAll<HTMLButtonElement>('.skin-choice')) {
    button.setAttribute('aria-pressed', String(button.value === selected));
  }
}

function chooseSkin(id: string) {
  selected = id;
  controls();
  void draw();
}

function render() {
  const account = wardrobe.account;
  const online = account?.kind === 'microsoft';
  const skins = wardrobe.skins.filter(skin => !builtInSkins.has(skin.id));
  document.querySelector('#wardrobe-account')!.textContent = account ? `${account.name} · ${online ? 'Microsoft / Minecraft Java' : 'Локальный профиль'}` : 'Примерка без аккаунта';
  applySkin.textContent = online ? `Применить скин на аккаунте ${account.name}` : account ? `Сохранить скин для ${account.name}` : 'Для применения выберите профиль';
  document.querySelector('#wardrobe-note')!.textContent = demo ? 'Выбор карточки — примерка. Изменения действуют до перезагрузки страницы лаунчера.'
    : online ? 'Выбор карточки — примерка. Кнопка «Применить» меняет внешность этого профиля Java Edition.'
    : desktop ? 'Для смены скина в игре войдите через Microsoft в «Аккаунтах» и откройте гардероб этого профиля.' : 'Браузерная примерка. Чтобы импортировать PNG или изменить скин аккаунта, откройте настольный лаунчер.';

  currentSkin.value = online ? 'current' : account?.skin ?? '';
  currentSkin.hidden = !online && !builtInSkins.has(currentSkin.value);
  fallbackSkin.hidden = !demo && !online && !skins.length && !account?.skin;
  fallbackSkin.textContent = online ? 'Сбросить скин' : 'Без своего скина';
  emptyGallery.hidden = skins.length > 0;
  const cards = skins.map(skin => {
    const row = skinCard.content.firstElementChild!.cloneNode(true) as HTMLElement;
    const button = row.querySelector<HTMLButtonElement>('.skin-choice')!;
    const remove = row.querySelector<HTMLButtonElement>('.remove-skin')!;
    button.value = skin.id;
    row.querySelector('strong')!.textContent = skin.name;
    row.querySelector('small')!.textContent = skin.model === 'slim' ? 'Slim' : 'Classic';
    const head = row.querySelector('canvas')!;
    void skinImage(skin.id).then(img => {
      const ctx = head.getContext('2d');
      ctx?.drawImage(img, 8, 8, 8, 8, 0, 0, 8, 8);
      ctx?.drawImage(img, 40, 8, 8, 8, 0, 0, 8, 8);
    }).catch(() => {}); // The card remains selectable; the preview shows any texture error.
    button.onclick = () => chooseSkin(skin.id);
    remove.title = `Удалить скин «${skin.name}»`;
    remove.setAttribute('aria-label', remove.title);
    remove.onclick = () => {
      pendingRemoval = skin;
      removeName.textContent = skin.name;
      removeDialog.showModal();
    };
    return row;
  });
  const focused = gallery.contains(document.activeElement);
  gallery.replaceChildren(...cards);
  controls();
  if (focused) gallery.querySelector<HTMLButtonElement>('.skin-choice[aria-pressed="true"]')?.focus({ preventScroll: true });
  void draw();
}

async function refresh() {
  const request = ++read;
  const next: Wardrobe = desktop || demo ? await run('wardrobe_state', { id: accountId }) : { account: null, skins: [] };
  if (request !== read) return;
  if (loaded && JSON.stringify(next) === JSON.stringify(wardrobe)) return;
  if (!loaded || next.account?.id !== wardrobe.account?.id) {
    const saved = desktop && next.account?.kind === 'microsoft' ? await cachedMicrosoftSkin(next.account.id, next.account.name) : undefined;
    if (request !== read) return;
    ++appearanceRequest;
    appearance = undefined;
    onlineSkin = saved;
    const accountSkin = next.skins.find(skin => skin.id === next.account?.skin);
    selected = next.account?.kind === 'microsoft' ? 'current' : accountSkin?.id ?? '';
  } else if (selected && selected !== 'current' && !next.skins.some(skin => skin.id === selected)) {
    selected = next.account?.kind === 'microsoft' ? 'current' : '';
  }
  loaded = true;
  wardrobe = next;
  render();
}

async function loadAppearance(previewCape?: string) {
  const account = wardrobe.account;
  if (account?.kind !== 'microsoft') return;
  const request = ++appearanceRequest;
  const checkedAt = Date.now();
  const profile = await run<Appearance>('minecraft_appearance', { id: account.id });
  if (request !== appearanceRequest) return;
  appearance = profile;
  capes.replaceChildren(new Option('Без плаща', ''), ...profile.capes.map(c => new Option(c.alias ?? c.id, c.id, false, c.state === 'ACTIVE')));
  if (previewCape !== undefined && Array.from(capes.options).some(option => option.value === previewCape)) capes.value = previewCape;
  render();
  if (!demo) {
    const active = profile.skins.find(s => s.state === 'ACTIVE') ?? null;
    const fresh = await refreshMicrosoftSkin(account.id, account.name, active, checkedAt);
    if (request !== appearanceRequest) return;
    onlineSkin = fresh;
    if (selected === 'current') void draw();
  }
}

async function apply(cape: boolean) {
  const account = wardrobe.account;
  if (!account || busy || (cape ? applyCape.disabled : applySkin.disabled)) return;
  busy = true; controls();
  status.textContent = 'Сохраняем…';
  try {
    if (cape) await run('apply_cape', { id: account.id, capeId: capes.value || null });
    else await run('apply_skin', { id: account.id, skinId: selected || null, ...(demo && { model: model.value }) });
    const saved = demo ? `${cape ? 'Плащ' : 'Скин'} применён для ${account.name}.`
      : account.kind === 'microsoft' ? `${cape ? 'Плащ' : 'Скин'} изменён на аккаунте ${account.name}.` : `Скин сохранён для ника ${account.name}.`;
    status.textContent = saved;
    if (account.kind === 'microsoft') {
      void loadAppearance(!cape && appearance ? capes.value : undefined).catch(error => {
        if (status.textContent === saved) status.textContent += ` Не удалось обновить предпросмотр: ${error}`;
      });
    } else await refresh();
  } catch (error) { status.textContent = String(error); }
  finally { busy = false; controls(); }
}

file.onchange = async () => {
  const files = Array.from(file.files ?? []);
  file.value = '';
  if (!files.length || busy) return;
  const variant = model.value;
  const added: Skin[] = [];
  const errors: string[] = [];
  busy = true; controls();
  try {
    for (const png of files) {
      try {
        if (png.size > 1024 * 1024) throw new Error('Скин должен быть не больше 1 МиБ');
        added.push(await run<Skin>('import_skin', { name: png.name.replace(/\.png$/i, ''), model: variant, data: Array.from(new Uint8Array(await png.arrayBuffer())) }));
      } catch (error) { errors.push(`${png.name}: ${error}`); }
    }
    if (added.length) { selected = added[added.length - 1].id; await refresh(); }
    status.textContent = [`Добавлено скинов: ${added.length}.`, ...errors].join(' ');
  } catch (error) { status.textContent = String(error); }
  finally { busy = false; controls(); }
};
applySkin.onclick = () => { void apply(false); };
applyCape.onclick = () => { void apply(true); };
currentSkin.onclick = () => chooseSkin(currentSkin.value);
fallbackSkin.onclick = () => chooseSkin('');
document.querySelector<HTMLButtonElement>('#cancel-skin-removal')!.onclick = () => removeDialog.close();
removeDialog.onclose = () => { if (!removeDialog.open) pendingRemoval = undefined; };
confirmRemoval.onclick = () => {
  if (!removeDialog.open || !pendingRemoval || busy) return;
  const { id } = pendingRemoval;
  removeDialog.close();
  const handled = !confirmRemoval.dispatchEvent(new CustomEvent('wardrobe:remove-skin', {
    bubbles: true, cancelable: true, detail: { id },
  }));
  if (!handled) status.textContent = 'Удаление доступно в настольном лаунчере.';
};
if (desktop || demo) removeDialog.addEventListener('wardrobe:remove-skin', async event => {
  event.preventDefault();
  if (busy) return;
  const { id } = (event as CustomEvent<{ id: string }>).detail;
  busy = true; controls();
  try {
    const warning = await run<string | null>('remove_skin', { id });
    cache.delete(id);
    await refresh();
    status.textContent = warning ? `Скин удалён из гардероба. ${warning}` : 'Скин удалён из гардероба.';
  } catch (error) { status.textContent = String(error); }
  finally { busy = false; controls(); }
});
capes.onchange = () => { void draw(); };
if (demo) {
  model.value = demo.model;
}
model.onchange = () => { if (!selected) void draw(); };
elytra.onchange = () => { if (viewer) viewer.playerObject.rotation.y = elytra.checked ? Math.PI : -0.25; void draw(); };
document.querySelector<HTMLButtonElement>('#turn-model')!.onclick = () => { if (viewer) viewer.playerObject.rotation.y += Math.PI / 2; };
window.addEventListener('pagehide', event => { if (!event.persisted) viewer?.dispose(); });
document.addEventListener('visibilitychange', () => { if (viewer) viewer.renderPaused = document.hidden; });

function readError(error: unknown) {
  ++appearanceRequest;
  wardrobe.account = null; appearance = undefined; onlineSkin = undefined; render(); status.textContent = String(error);
}
let profileRefresh: Promise<void> | undefined;
function refreshProfile(report = false) {
  if (busy || profileRefresh) return;
  profileRefresh = (async () => {
    await refresh();
    if (wardrobe.account?.kind !== 'microsoft') return;
    const activeCape = appearance?.capes.find(cape => cape.state === 'ACTIVE')?.id ?? '';
    const previewCape = appearance && capes.value !== activeCape ? capes.value : undefined;
    if (report) status.textContent = 'Обновляем плащи…';
    await loadAppearance(previewCape);
    if (report) status.textContent = 'Список плащей обновлён.';
  })().catch(error => { status.textContent = String(error); }).finally(() => {
    profileRefresh = undefined;
    controls();
  });
  controls();
}
refreshAppearance.onclick = () => refreshProfile(true);
async function start() {
  try { await refresh(); } catch (error) { readError(error); }
  const load = loadAppearance().catch(error => { status.textContent = String(error); });
  const account = wardrobe.account;
  if (desktop && account?.kind === 'microsoft' && !onlineSkin) {
    const request = appearanceRequest;
    const skin = await publicMicrosoftSkin(account.id, account.name).catch(() => undefined);
    if (request === appearanceRequest && !appearance && skin) {
      onlineSkin = skin;
      if (selected === 'current') void draw();
    }
  }
  await load;
  window.addEventListener('focus', () => refreshProfile());
}
void start();
