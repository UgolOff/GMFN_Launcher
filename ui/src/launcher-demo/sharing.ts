import type { PlayInstance } from '../play-screen';
import { mountPackDialog, type PackPreview } from '../sharing';
import { encodePack, maxLinkLength, previewPack } from './pack-link';

const storagePrefix = 'gmfn-demo-pack:';

export async function mountDemoSharing(root: HTMLElement, getInstances: () => readonly PlayInstance[], addInstance: (instance: PlayInstance) => void) {
  const catalog = root.querySelector<HTMLDialogElement>('#catalog-dialog')!;
  const dialog = root.querySelector<HTMLDialogElement>('#pack-dialog')!;
  const importButton = root.querySelector<HTMLButtonElement>('#import-pack')!;
  const addButton = root.querySelector<HTMLButtonElement>('#add-version')!;
  const form = catalog.querySelector('form')!;
  const footer = form.querySelector('footer')!;
  const close = footer.querySelector<HTMLButtonElement>('[data-close]')!;
  const packs = new Map<string, string>();
  const instances: PlayInstance[] = [];

  function remember(id: string, pack: PackPreview, link: string): PlayInstance {
    packs.set(id, link);
    return { id, name: pack.name, versionId: pack.minecraft, loader: pack.loader };
  }

  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(storagePrefix)) continue;
      const link = localStorage.getItem(key);
      if (!link) continue;
      try { instances.push(remember(key.slice(storagePrefix.length), await previewPack(link), link)); }
      catch (error) { console.warn('Не удалось прочитать импортированную сборку', error); }
    }
  } catch (error) { console.warn('Не удалось открыть сохранённые сборки', error); }

  const { share, openImport } = mountPackDialog(root, {
    preview: previewPack,
    async exportLink(id) {
      const link = packs.get(id);
      if (link) {
        const compact = await encodePack(await previewPack(link));
        return compact.length < link.length ? compact : link;
      }
      const instance = getInstances().find(item => item.id === id);
      if (!instance) throw new Error('Сборка не найдена.');
      // shortcut: browser catalog entries have no installed files to include in an export.
      return encodePack({ name: instance.name, minecraft: instance.versionId, loader: instance.loader ?? null, files: [] });
    },
    async install(link, pack) {
      const id = crypto.randomUUID();
      try { localStorage.setItem(storagePrefix + id, link); }
      catch (error) { throw new Error('Не удалось сохранить сборку в браузере.', { cause: error }); }
      addInstance(remember(id, pack, link));
      catalog.close();
      dialog.addEventListener('close', () => {
        root.querySelector<HTMLButtonElement>(`button[data-instance-id="${id}"]`)?.focus();
      }, { once: true });
    },
  });

  form.querySelector('[role=status]')!.textContent = 'Каталог Mojang доступен в настольном лаунчере.';
  for (const field of form.querySelectorAll<HTMLInputElement | HTMLSelectElement>('input, select')) field.disabled = true;
  close.onclick = () => catalog.close();
  importButton.hidden = false;
  importButton.autofocus = true;
  importButton.setAttribute('aria-haspopup', 'dialog');
  addButton.setAttribute('aria-haspopup', 'dialog');
  root.querySelector<HTMLTextAreaElement>('#pack-link')!.maxLength = maxLinkLength;
  importButton.onclick = () => openImport();

  return { instances, openCatalog: () => catalog.showModal(), share };
}
