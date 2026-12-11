import { invoke } from '@tauri-apps/api/core';
import { mountLauncherLayout } from './launcher-demo/preview';
import { drawHead, loadSkin, mountSkinPreview, type DemoSkin, type SkinModel } from './launcher-demo/skin-preview';
import { cachedMicrosoftSkin, refreshMicrosoftSkin } from './microsoft-skin';
import type { Wardrobe, Appearance } from './wardrobe';

export type Profile = NonNullable<Wardrobe['account']>;
type Preview = { image: Promise<DemoSkin>; checked?: boolean; refresh?: Promise<DemoSkin | undefined> };

export function mountDesktopLayout(root: HTMLElement, select: (id: string) => void) {
  const find = <T extends HTMLElement = HTMLElement>(id: string) => root.querySelector<T>(`#${id}`)!;
  const loginActions = find('microsoft-login').parentElement!;
  const loginStatus = find('login-status'), profileStatus = find('profile-status');
  const remove = find('remove-account');
  const layout = mountLauncherLayout(root);
  const { profiles, accountHero, accountsPanel } = layout;
  const wardrobe = find('demo-open-wardrobe');
  loginActions.querySelector('#open-wardrobe')!.remove();
  wardrobe.id = 'open-wardrobe';
  const microsoft = find('demo-microsoft-panel').querySelector('aside')!;
  microsoft.append(loginActions, loginStatus);
  const form = find<HTMLFormElement>('demo-nickname-form');
  form.id = 'account-form'; form.querySelector('input')!.id = 'nickname';
  const notice = document.createElement('p'); notice.setAttribute('role', 'status'); form.append(notice);
  profiles.append(remove, profileStatus);
  const scene = accountHero.querySelector<HTMLElement>('.demo-account-scene')!;
  const portrait = mountSkinPreview(scene);
  const template = find<HTMLTemplateElement>('demo-account-option');
  const fallback = new URL('./launcher-demo/steve.png', import.meta.url);
  const textures = new Map<string, Preview>();
  let shownAccount: string | undefined, shownSkin: DemoSkin | undefined;
  let generation = 0;

  async function localSkin(profile: Profile) {
    if (!profile.skin) return loadSkin(profile.name, 'classic', fallback);
    const data = await invoke<Wardrobe>('wardrobe_state', { id: profile.id });
    const model: SkinModel = data.skins.find(s => s.id === profile.skin)?.model ?? 'classic';
    const bytes = await invoke<ArrayBuffer>('skin_bytes', { id: profile.skin });
    const url = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
    try { return await loadSkin(profile.name, model, new URL(url)); } finally { URL.revokeObjectURL(url); }
  }

  function checkSkin(profile: Profile, preview: Preview) {
    if (!preview.checked) {
      preview.checked = true;
      preview.refresh = preview.image.then(async previous => {
        const checkedAt = Date.now();
        const appearance = await invoke<Appearance>('minecraft_appearance', { id: profile.id });
        const fresh = await refreshMicrosoftSkin(profile.id, profile.name, appearance, checkedAt) ?? await loadSkin(profile.name, 'classic', fallback);
        if (previous.image.src === fresh.image.src && previous.model === fresh.model) return;
        preview.image = Promise.resolve(fresh);
        return fresh;
      }).catch(() => undefined).finally(() => { preview.refresh = undefined; });
    }
    return preview.refresh;
  }

  function render(accounts: Profile[], selected: string | null) {
    const request = ++generation;
    const current = accounts.find(a => a.id === selected);
    find('demo-profile-name').textContent = current?.name ?? 'игрок';
    find('demo-profile-kind').textContent = !current ? 'Профиль не выбран' : current.kind === 'local' ? 'Локальный аккаунт' : 'Лицензионный аккаунт';
    accountHero.dataset.kind = current?.kind ?? '';
    scene.hidden = !current || shownAccount !== current.id;
    if (accountsPanel.hidden) return;
    const focused = profiles.querySelector<HTMLInputElement>('input[type=radio]:focus')?.value;
    for (const kind of ['microsoft', 'local'] as const) {
      const list = find(`demo-${kind}-list`);
      list.replaceChildren();
      for (const profile of accounts.filter(a => a.kind === kind)) {
        const row = template.content.firstElementChild!.cloneNode(true) as HTMLLabelElement;
        const input = row.querySelector('input')!, head = row.querySelector('canvas')!;
        input.value = profile.id; input.checked = profile.id === selected;
        input.onchange = () => select(profile.id);
        row.querySelector('strong')!.textContent = profile.name;
        row.querySelector('small span')!.textContent = kind === 'local' ? 'Без лицензии' : 'Лицензия';
        row.querySelector('small svg')!.toggleAttribute('hidden', kind === 'local');
        row.querySelector('small use')!.setAttribute('href', '#demo-microsoft');
        list.append(row);
        head.hidden = true;
        if (profile === current || kind === 'microsoft') {
          const key = `${kind}:${profile.id}:${kind === 'local' ? profile.skin ?? '' : ''}`;
          let preview = textures.get(key);
          if (!preview) {
            const image = kind === 'microsoft'
              ? cachedMicrosoftSkin(profile.id, profile.name).then(skin => skin ?? loadSkin(profile.name, 'classic', fallback))
              : localSkin(profile).catch(() => loadSkin(profile.name, 'classic', fallback));
            preview = { image };
            textures.set(key, preview);
          }
          const paint = (skin?: DemoSkin) => {
            if (!skin || request !== generation || accountsPanel.hidden) return;
            if (profile === current) {
              if (shownAccount !== profile.id || shownSkin !== skin) portrait.show(skin, true);
              shownAccount = profile.id; shownSkin = skin; scene.hidden = false;
            }
            if (kind === 'microsoft' || profile.skin) {
              drawHead(head, skin); head.hidden = false; row.querySelector('.demo-account-avatar svg')!.setAttribute('hidden', '');
            }
          };
          const report = (error: unknown) => { if (request === generation) profileStatus.textContent = String(error); };
          void preview.image.then(paint).catch(report);
          if (kind === 'microsoft') void checkSkin(profile, preview)?.then(paint).catch(report);
        }
        if (focused === profile.id) input.focus({ preventScroll: true });
      }
      if (!list.childElementCount) list.textContent = kind === 'local' ? 'Пока нет локальных профилей.' : 'Пока нет профилей Microsoft.';
    }
  }
  function refreshSkins() {
    for (const preview of textures.values()) if (!preview.refresh) preview.checked = false;
  }

  return { ...layout, render, stop: portrait.stop, refreshSkins, clearSkins: () => textures.clear() };
}
