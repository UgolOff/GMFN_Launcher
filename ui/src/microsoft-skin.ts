import { invoke } from '@tauri-apps/api/core';
import { loadSkin, type DemoSkin, type SkinModel } from './launcher-demo/skin-preview';

type ActiveSkin = { url: string; variant: string | null };
type SavedPreview = { url: string | null; png: string | null; model: SkinModel; checkedAt: number };
const key = (id: string) => `gmfn-minecraft-skin:${id}`;

function savedPreview(id: string): SavedPreview | undefined {
  try {
    const saved = JSON.parse(localStorage.getItem(key(id)) ?? 'null');
    if (!saved || !Number.isFinite(saved.checkedAt) || (saved.model !== 'classic' && saved.model !== 'slim')) return;
    if (saved.url === null && saved.png === null) return saved;
    if (typeof saved.url === 'string' && typeof saved.png === 'string' && saved.png.startsWith('data:image/png;base64,')) return saved;
  } catch { /* A missing or unreadable cache is treated as empty. */ }
}

async function decode(name: string, model: SkinModel, png: string) {
  const skin = await loadSkin(name, model, new URL(png));
  const { naturalWidth: width, naturalHeight: height } = skin.image;
  if (width !== 64 || (height !== 64 && (height !== 32 || model !== 'classic'))) {
    throw new Error('Неподдерживаемый размер скина Minecraft');
  }
  return skin;
}

export async function cachedMicrosoftSkin(id: string, name: string) {
  const saved = savedPreview(id);
  return saved?.png ? decode(name, saved.model, saved.png).catch(() => undefined) : undefined;
}

export async function publicMicrosoftSkin(id: string, name: string) {
  const checkedAt = Date.now();
  const saved = savedPreview(id);
  if (saved && checkedAt - saved.checkedAt < 60_000) {
    const cached = await cachedMicrosoftSkin(id, name);
    if (cached || saved.png === null) return cached;
  }
  const active = await invoke<ActiveSkin | null>('minecraft_skin', { id });
  return refreshMicrosoftSkin(id, name, active, checkedAt);
}

export async function refreshMicrosoftSkin(id: string, name: string, active: ActiveSkin | null, checkedAt: number) {
  const model = active?.variant?.toLowerCase() === 'slim' ? 'slim' : 'classic';
  const url = active?.url.replace(/^http:\/\/textures\.minecraft\.net\//, 'https://textures.minecraft.net/') ?? null;
  const saved = savedPreview(id);
  let skin: DemoSkin | undefined;
  if (url !== null) {
    if (saved?.url === url && saved.model === model && saved.png) {
      skin = await decode(name, model, saved.png).catch(() => undefined);
    }
    if (!skin) {
      const bytes = await invoke<ArrayBuffer>('minecraft_texture', { url });
      const png = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result as string);
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(new Blob([bytes], { type: 'image/png' }));
      });
      skin = await decode(name, model, png);
    }
  }
  // The account screen and wardrobe can finish checking the same profile in either order.
  const latest = savedPreview(id);
  if (latest && latest.checkedAt > checkedAt) return cachedMicrosoftSkin(id, name);
  const next: SavedPreview = { url, png: skin?.image.src ?? null, model, checkedAt };
  try { localStorage.setItem(key(id), JSON.stringify(next)); } catch { /* The decoded skin still works in this window. */ }
  return skin;
}
