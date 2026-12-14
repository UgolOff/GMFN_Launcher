import { mountLauncherLayout } from './launcher-demo/preview';
import { drawHead, loadSkin, mountSkinPreview, type DemoSkin } from './launcher-demo/skin-preview';
import { cachedMicrosoftSkin, publicMicrosoftSkin } from './microsoft-skin';
import type { Wardrobe } from './wardrobe';

export type Profile = NonNullable<Wardrobe['account']>;
type Preview = { image: Promise<DemoSkin>; checked?: boolean; refresh?: Promise<DemoSkin | undefined> };

export function mountDesktopLayout(root: HTMLElement, select: (id: string) => void, remove: (id: string) => void) {
  const find = <T extends HTMLElement = HTMLElement>(id: string) => root.querySelector<T>(`#${id}`)!;
  const loginActions = find('microsoft-login').parentElement!;
  const loginStatus = find('login-status'), profileStatus = find('profile-status');
  const accountMenu = find('account-menu'), accountMenuTitle = find('account-menu-title'), removeAccount = find<HTMLButtonElement>('remove-account');
  let menuAccount: Profile | undefined;
  let currentAccount: Profile | undefined;
  let microsoftPanel: HTMLElement | undefined;
  let wardrobe: HTMLElement | undefined;
  removeAccount.onclick = () => {
    const id = menuAccount?.id;
    accountMenu.hidePopover();
    if (id) remove(id);
  };
  function openAccountMenu(profile: Profile, event: MouseEvent) {
    menuAccount = profile;
    accountMenuTitle.textContent = profile.name;
    accountMenu.showPopover();
    const { clientWidth, clientHeight } = document.documentElement;
    accountMenu.style.left = `${Math.max(8, Math.min(event.clientX, clientWidth - accountMenu.offsetWidth - 8))}px`;
    accountMenu.style.top = `${Math.max(8, Math.min(event.clientY, clientHeight - accountMenu.offsetHeight - 8))}px`;
    removeAccount.focus({ preventScroll: true });
  }
  function syncWardrobe() {
    if (wardrobe && microsoftPanel) {
      wardrobe.hidden = currentAccount?.kind !== 'microsoft' || microsoftPanel.hidden;
    }
  }
  const layout = mountLauncherLayout(root, syncWardrobe);
  const { profiles, accountHero, accountsPanel } = layout;
  microsoftPanel = find('demo-microsoft-panel');
  wardrobe = find('demo-open-wardrobe');
  loginActions.querySelector('#open-wardrobe')!.remove();
  wardrobe.id = 'open-wardrobe';
  syncWardrobe();
  const microsoft = microsoftPanel.querySelector('aside')!;
  microsoft.append(loginActions, wardrobe, loginStatus);
  const form = find<HTMLFormElement>('demo-nickname-form');
  form.id = 'account-form'; form.querySelector('input')!.id = 'nickname';
  const notice = document.createElement('p'); notice.setAttribute('role', 'status'); form.append(notice);
  profiles.append(profileStatus);
  const scene = accountHero.querySelector<HTMLElement>('.demo-account-scene')!;
  const portrait = mountSkinPreview(scene);
  const template = find<HTMLTemplateElement>('demo-account-option');
  const fallback = new URL('./launcher-demo/steve.png', import.meta.url);
  const textures = new Map<string, Preview>();
  let shownAccount: string | undefined, shownSkin: DemoSkin | undefined;
  let generation = 0;

  function checkSkin(profile: Profile, preview: Preview) {
    if (!preview.checked) {
      preview.checked = true;
      preview.refresh = preview.image.then(async previous => {
        const fresh = await publicMicrosoftSkin(profile.id, profile.name) ?? await loadSkin(profile.name, 'classic', fallback);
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
    currentAccount = current;
    syncWardrobe();
    find('demo-profile-name').textContent = current?.name ?? 'игрок';
    find('demo-profile-kind').textContent = !current
      ? 'Профиль не выбран'
      : current.kind === 'microsoft'
        ? 'Лицензионный аккаунт'
        : current.kind === 'ely'
          ? 'Локальный аккаунт · Ely.by'
          : 'Локальный аккаунт';
    accountHero.dataset.kind = current?.kind ?? '';
    scene.hidden = !current || shownAccount !== current.id;
    if (accountsPanel.hidden) return;
    const focused = profiles.querySelector<HTMLInputElement>('input[type=radio]:focus')?.value;
    const groups: [string, Profile[]][] = [
      ['microsoft', accounts.filter(a => a.kind === 'microsoft')],
      ['local', accounts.filter(a => a.kind !== 'microsoft')],
    ];
    for (const [group, items] of groups) {
      const list = find(`demo-${group}-list`);
      list.replaceChildren();
      for (const profile of items) {
        const remoteSkin = profile.kind === 'microsoft' || profile.kind === 'ely';
        const row = template.content.firstElementChild!.cloneNode(true) as HTMLLabelElement;
        const input = row.querySelector('input')!, head = row.querySelector('canvas')!;
        input.value = profile.id; input.checked = profile.id === selected;
        input.onchange = () => select(profile.id);
        row.oncontextmenu = (event) => { event.preventDefault(); openAccountMenu(profile, event); };
        row.querySelector('strong')!.textContent = profile.name;
        row.querySelector('small span')!.textContent = profile.kind === 'microsoft'
          ? 'Лицензия'
          : profile.kind === 'ely'
            ? 'Ely.by · со скином'
            : 'Без лицензии';
        row.querySelector('small svg')!.toggleAttribute('hidden', !remoteSkin);
        if (remoteSkin) row.querySelector('small use')!.setAttribute('href', profile.kind === 'ely' ? '#demo-ely' : '#demo-microsoft');
        list.append(row);
        head.hidden = true;
        if (profile === current || remoteSkin) {
          const key = `${profile.kind}:${profile.id}`;
          let preview = textures.get(key);
          if (!preview) {
            const image = remoteSkin
              ? cachedMicrosoftSkin(profile.id, profile.name).then(skin => skin ?? loadSkin(profile.name, 'classic', fallback))
              : loadSkin(profile.name, 'classic', fallback);
            preview = { image };
            textures.set(key, preview);
          }
          const paint = (skin?: DemoSkin) => {
            if (!skin || request !== generation || accountsPanel.hidden) return;
            if (profile === current) {
              if (shownAccount !== profile.id || shownSkin !== skin) portrait.show(skin, true);
              shownAccount = profile.id; shownSkin = skin; scene.hidden = false;
            }
            if (remoteSkin) {
              drawHead(head, skin); head.hidden = false; row.querySelector('.demo-account-avatar svg')!.setAttribute('hidden', '');
            }
          };
          const report = (error: unknown) => { if (request === generation) profileStatus.textContent = String(error); };
          void preview.image.then(paint).catch(report);
          if (remoteSkin) void checkSkin(profile, preview)?.then(paint).catch(report);
        }
        if (focused === profile.id) input.focus({ preventScroll: true });
      }
      if (!list.childElementCount) list.textContent = group === 'local' ? 'Пока нет локальных профилей.' : 'Пока нет профилей Microsoft.';
    }
  }
  function refreshSkins() {
    for (const preview of textures.values()) if (!preview.refresh) preview.checked = false;
  }

  return { ...layout, render, stop: portrait.stop, refreshSkins, clearSkins: () => textures.clear() };
}
