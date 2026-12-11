import { loaderNames, type PlayInstance } from '../play-screen';
import { mountPackDialog, type Pack } from '../sharing';

const linkPrefix = 'gmfn://pack/v1/';
const storagePrefix = 'gmfn-demo-pack:';
const maxLinkLength = 256 * 1024;
const maxManifestBytes = 512 * 1024;
const unsafeText = /[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u;

function validIdentifier(value: unknown) {
  return typeof value === 'string' && /^[a-z0-9_.+-]{1,180}$/i.test(value) && value !== '.' && value !== '..';
}

function validFile(file: Pack['files'][number], loader: Pack['loader']) {
  return file && (file.kind === 'mod' ? !!loader : file.kind === 'shader' || file.kind === 'resourcepack') &&
    typeof file.name === 'string' && !unsafeText.test(file.name) && !/[\\/:*?"<>|]/.test(file.name) &&
    file.name.toLowerCase().endsWith(file.kind === 'mod' ? '.jar' : '.zip') &&
    Number.isSafeInteger(file.size) && file.size > 0 && file.size <= 4 * 1024 ** 3 &&
    typeof file.sha512 === 'string' && /^[a-f0-9]{128}$/.test(file.sha512) &&
    (file.pin == null || ((file.pin.source === 'modrinth' || file.pin.source === 'curseforge') &&
      validIdentifier(file.pin.project) && validIdentifier(file.pin.version)));
}

async function previewPack(link: string): Promise<Pack> {
  if (link.length > maxLinkLength) throw new Error('Ссылка слишком велика.');
  if (!link.startsWith(linkPrefix)) throw new Error(`Ожидалась ссылка ${linkPrefix}`);
  const payload = link.slice(linkPrefix.length);
  if (!/^[a-z0-9_-]+$/i.test(payload)) throw new Error('Повреждённая ссылка GMFN.');

  let pack: Partial<Pack> | null;
  try {
    const compressed = Uint8Array.from(atob(payload.replaceAll('-', '+').replaceAll('_', '/')), char => char.charCodeAt(0));
    let size = 0;
    const limit = new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, controller) {
        size += chunk.byteLength;
        if (size > maxManifestBytes) throw new Error('Манифест слишком велик.');
        controller.enqueue(chunk);
      },
    });
    const decoded = new Blob([compressed]).stream().pipeThrough(new DecompressionStream('deflate')).pipeThrough(limit);
    pack = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(await new Response(decoded).arrayBuffer()));
  } catch {
    throw new Error('Манифест сборки повреждён или слишком велик.');
  }

  const name = typeof pack?.name === 'string' ? pack.name.trim() : '';
  const loader = pack?.loader ?? null;
  if (!name || [...name].length > 128 || unsafeText.test(name) ||
      typeof pack?.minecraft !== 'string' || !/^[a-z0-9 ._+-]{1,180}$/i.test(pack.minecraft) ||
      (loader !== null && (typeof loader.kind !== 'string' || !Object.hasOwn(loaderNames, loader.kind) || !validIdentifier(loader.version))) ||
      !Array.isArray(pack.files) || pack.files.length > 512 || !pack.files.every(file => validFile(file, loader)) ||
      pack.files.reduce((bytes, file) => bytes + file.size, 0) > 16 * 1024 ** 3) {
    throw new Error('Некорректный манифест сборки.');
  }
  return { name, minecraft: pack.minecraft, loader, files: pack.files };
}

async function exportVersion(instance: PlayInstance) {
  const pack: Pack = { name: instance.name, minecraft: instance.versionId, loader: instance.loader ?? null, files: [] };
  const stream = new Blob([JSON.stringify(pack)]).stream().pipeThrough(new CompressionStream('deflate'));
  const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  const payload = btoa(Array.from(bytes, byte => String.fromCharCode(byte)).join(''));
  return linkPrefix + payload.replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
}

export async function mountDemoSharing(root: HTMLElement, getInstances: () => readonly PlayInstance[], addInstance: (instance: PlayInstance) => void) {
  const catalog = root.querySelector<HTMLDialogElement>('#catalog-dialog')!;
  const dialog = root.querySelector<HTMLDialogElement>('#pack-dialog')!;
  const importButton = root.querySelector<HTMLButtonElement>('#import-pack')!;
  const addButton = root.querySelector<HTMLButtonElement>('#add-version')!;
  const form = catalog.querySelector('form')!;
  const footer = form.querySelector('footer')!;
  const close = footer.querySelector<HTMLButtonElement>('[data-close]')!;
  const links = new Map<string, string>();
  const instances: PlayInstance[] = [];

  function remember(id: string, link: string, pack: Pack): PlayInstance {
    links.set(id, link);
    return { id, name: pack.name, versionId: pack.minecraft, loader: pack.loader };
  }

  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(storagePrefix)) continue;
      const link = localStorage.getItem(key);
      if (!link) continue;
      try { instances.push(remember(key.slice(storagePrefix.length), link, await previewPack(link))); }
      catch (error) { console.warn('Не удалось прочитать импортированную сборку', error); }
    }
  } catch (error) { console.warn('Не удалось открыть сохранённые сборки', error); }

  const { share, openImport } = mountPackDialog(root, {
    preview: previewPack,
    async exportLink(id) {
      const link = links.get(id);
      if (link) return link;
      const instance = getInstances().find(item => item.id === id);
      if (!instance) throw new Error('Сборка не найдена.');
      // shortcut: browser catalog entries have no installed files to include in an export.
      return exportVersion(instance);
    },
    async install(link, pack) {
      const id = crypto.randomUUID();
      try { localStorage.setItem(storagePrefix + id, link); }
      catch (error) { throw new Error('Не удалось сохранить сборку в браузере.', { cause: error }); }
      addInstance(remember(id, link, pack));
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
  dialog.querySelector('textarea')!.maxLength = maxLinkLength;
  importButton.onclick = () => openImport();

  return { instances, openCatalog: () => catalog.showModal(), share };
}
