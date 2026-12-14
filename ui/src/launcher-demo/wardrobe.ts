import type { invoke } from '@tauri-apps/api/core';
import type { Appearance, Wardrobe } from '../wardrobe';
import { drawFlatSkin, loadSkin, type DemoSkin, type SkinModel } from './skin-preview';

export type DemoAccount = {
  kind: 'microsoft' | 'local' | 'ely';
  name: string;
  model: SkinModel;
  skin?: DemoSkin;
  savedSkin?: string;
  cape?: boolean;
};

type DemoWardrobe = {
  id: string;
  model: SkinModel;
  baseUrl: (model: string) => string;
  skinUrl: (id: string) => string;
  request: typeof invoke;
};

declare global {
  interface Window {
    getDemoWardrobe?: (id: string) => DemoWardrobe | undefined;
  }
}

async function readPng(name: string, model: SkinModel, data: number[]) {
  const bytes = Uint8Array.from(data);
  const pngSignature = [137, 80, 78, 71, 13, 10, 26, 10];
  if (bytes.length < 24 || !pngSignature.every((byte, index) => byte === bytes[index])) {
    throw new Error('Выберите скин в формате PNG');
  }
  const header = new DataView(bytes.buffer);
  const height = header.getUint32(20);
  if (header.getUint32(16) !== 64 || (height !== 64 && !(height === 32 && model === 'classic'))) {
    throw new Error('Ожидается PNG 64×64 (для Classic также 64×32)');
  }
  const url = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(new Blob([bytes], { type: 'image/png' }));
  });
  return loadSkin(name.trim() || 'Скин', model, new URL(url));
}

export function mountDemoWardrobe(accounts: DemoAccount[], baseSkins: Record<SkinModel, DemoSkin>, onSkinChange: (account: DemoAccount) => void) {
  const gallery = new Map([['steve', baseSkins.classic], ['alex', baseSkins.slim]]);
  const accountId = (account: DemoAccount) => `${account.kind}:${account.name}`;
  const capeUrl = new URL('../../assets/preview-wings.svg', import.meta.url).href;

  window.getDemoWardrobe = id => {
    const profile = accounts.find(account => account.kind === 'microsoft' && accountId(account) === id);
    if (!profile) return;
    const account = profile;

    function getSkin(key: string) {
      const skin = gallery.get(key);
      if (!skin) throw new Error('Этот скин уже удалён из гардероба.');
      return skin;
    }

    async function request(command: string, args: {
      id?: string; skinId?: string | null; capeId?: string | null; name?: string; model?: SkinModel; data?: number[];
    } = {}) {
      switch (command) {
        case 'wardrobe_state': {
          const state: Wardrobe = {
            account: { id, name: account.name, kind: account.kind, skin: account.savedSkin ?? null },
            skins: Array.from(gallery, ([id, { name, model }]) => ({ id, name, model })),
          };
          return state;
        }
        case 'minecraft_appearance': {
          const skin = account.skin ?? baseSkins[account.model];
          const appearance: Appearance = {
            skins: [{ id: 'current', url: skin.image.src, variant: skin.model, alias: null, state: 'ACTIVE' }],
            capes: [{ id: 'demo-cape', url: capeUrl, variant: null, alias: 'Плащ', state: account.cape === false ? 'INACTIVE' : 'ACTIVE' }],
          };
          return appearance;
        }
        case 'import_skin': {
          const skin = await readPng(args.name!, args.model!, args.data!);
          const key = crypto.randomUUID();
          gallery.set(key, skin);
          return { id: key, name: skin.name, model: skin.model };
        }
        case 'apply_skin': {
          const skin = args.skinId ? getSkin(args.skinId) : undefined;
          account.skin = skin;
          account.model = skin?.model ?? args.model ?? account.model;
          account.savedSkin = account.kind === 'local' ? args.skinId ?? undefined : undefined;
          onSkinChange(account);
          return;
        }
        case 'remove_skin':
          if (!args.id || !gallery.delete(args.id)) return null;
          for (const profile of accounts) {
            if (profile.savedSkin !== args.id) continue;
            profile.savedSkin = undefined;
            profile.skin = undefined;
            onSkinChange(profile);
          }
          return null;
        case 'apply_cape':
          account.cape = args.capeId === 'demo-cape';
          return;
        default:
          throw new Error('Неподдерживаемая команда гардероба');
      }
    }

    return {
      id,
      model: account.model,
      baseUrl: model => (model === 'slim' ? baseSkins.slim : baseSkins.classic).image.src,
      skinUrl: key => getSkin(key).image.src,
      request: request as typeof invoke,
    };
  };

  return (account: DemoAccount) => {
    const id = accountId(account);
    const url = new URL('./wardrobe.html', location.href);
    url.searchParams.set('demoAccount', id);
    window.open(url, `gmfn-demo-wardrobe-${id}`, 'popup,width=1100,height=730');
  };
}

export function connectDemoWardrobe() {
  const id = new URLSearchParams(location.search).get('demoAccount');
  if (!id) return;
  const opener = window.opener as Window | null;
  let demo: DemoWardrobe | undefined;
  try { demo = opener?.getDemoWardrobe?.(id); } catch { return; }
  if (!demo) return;

  let flat: HTMLCanvasElement | undefined;
  return {
    ...demo,
    showFlatSkin(canvas: HTMLCanvasElement, image: HTMLImageElement, model: SkinModel) {
      if (!flat) {
        flat = canvas.cloneNode(false) as HTMLCanvasElement;
        flat.width = 32;
        flat.height = 37;
        flat.style.width = '240px';
        flat.style.imageRendering = 'pixelated';
        flat.setAttribute('aria-label', 'Фронтальный предпросмотр персонажа');
        canvas.replaceWith(flat);
        document.querySelector<HTMLButtonElement>('#turn-model')!.disabled = true;
        document.querySelector<HTMLInputElement>('#show-elytra')!.disabled = true;
      }
      drawFlatSkin(flat, { image, model });
    },
  };
}
