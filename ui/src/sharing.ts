import { invoke } from '@tauri-apps/api/core';
import type { PlayInstance } from './play-screen';

type Pin = { source: 'modrinth' | 'curseforge'; project: string; version: string };
export type Pack = { name: string; minecraft: string; loader: NonNullable<PlayInstance['loader']> | null;
  filesHash?: string;
  files: {kind: 'mod' | 'shader' | 'resourcepack'; name: string; size: number; pin?: Pin | null; sha512?: string; sha512Prefix?: string}[] };
export type PackReference = {kind: Pack['files'][number]['kind']; reference: Pick<Pin, 'source' | 'version'> & {selector?: string}};
export type PackPreview = Omit<Pack, 'files'> & {files: (Pack['files'][number] | PackReference)[]};
type Review = { name: string; sha512: string; catalog: Pin | null; trusted: boolean; changed: boolean };
type SharedPack = { link: string; pack: Pack; archive: string | null };

type PackActions = {
  preview(link: string): Promise<PackPreview>;
  exportLink(id: string): Promise<string | SharedPack>;
  install(link: string, pack: PackPreview, localFiles: string[]): Promise<void>;
  pickFiles?: () => Promise<string[]>;
};

export function mountPackDialog(root: HTMLElement, actions: PackActions, onImportBack?: (restoreFocus?: boolean) => void) {
  const dialog = root.querySelector<HTMLDialogElement>('#pack-dialog')!;
  const form = root.querySelector<HTMLElement>('#pack-form')!;
  const inlineHost = root.querySelector<HTMLElement>('#catalog-link-import');
  const title = form.querySelector('h2')!;
  const link = form.querySelector('textarea')!;
  const summary = form.querySelector('#pack-summary')!;
  const warning = form.querySelector<HTMLElement>('#pack-warning')!;
  const files = form.querySelector('ul')!;
  const info = form.querySelector('[role=status]')!;
  const action = form.querySelector<HTMLButtonElement>('#pack-action')!;
  const pick = form.querySelector<HTMLButtonElement>('#pack-local')!;
  const close = form.querySelector<HTMLButtonElement>('[data-close]')!;
  const pickFiles = actions.pickFiles;
  let mode: 'dialog' | 'share' | 'import' = 'dialog';
  let previewed: { link: string; pack: PackPreview } | undefined;
  let localFiles: string[] = [];
  let revision = 0;
  const visible = () => mode === 'import' ? !!inlineHost && !inlineHost.hidden : dialog.open;
  close.onclick = () => {
    if (mode === 'import') { revision++; onImportBack?.(); }
    else dialog.close();
  };
  dialog.onclose = () => { if (!dialog.open) revision++; };
  dialog.oncancel = event => { if (close.disabled) event.preventDefault(); };

  function reset() {
    revision++;
    previewed = undefined;
    localFiles = [];
    summary.textContent = info.textContent = '';
    files.replaceChildren();
    pick.hidden = warning.hidden = true;
    action.textContent = link.readOnly ? 'Скопировать ссылку' : 'Посмотреть состав';
    action.disabled = !link.value.trim();
  }
  link.oninput = reset;

  function showPack(input: string, pack: PackPreview, archive?: string | null) {
    previewed = { link: input, pack };
    const known = pack.files.filter((f): f is Pack['files'][number] => !('reference' in f));
    const mb = known.reduce((sum, f) => sum + f.size, 0) / 1048576;
    const size = known.length === pack.files.length ? ` (${mb.toFixed(1)} МиБ)` : '';
    summary.textContent = `${pack.name} · Minecraft ${pack.minecraft} · ${pack.loader ? `${pack.loader.kind} ${pack.loader.version}` : 'Vanilla'} · Файлов: ${pack.files.length}${size}`;
    files.replaceChildren(...pack.files.map(f => {
      const li = document.createElement('li');
      if ('reference' in f) { li.textContent = `${f.reference.source} · ${f.reference.version}`; return li; }
      const details = document.createElement('details'), label = document.createElement('summary');
      label.textContent = `${f.name} — ${f.pin ? `${f.pin.source} · ${f.pin.project} · ${f.pin.version}` : 'нужна локальная копия'}`;
      const checksum = f.sha512 ? `SHA-512: ${f.sha512}` : f.sha512Prefix ? `Начало SHA-512: ${f.sha512Prefix}…` : 'Файл проверяется по каталогу и общей контрольной сумме сборки.';
      details.append(label, checksum); li.append(details); return li;
    }));
    const manual = known.some(f => !f.pin);
    warning.hidden = link.readOnly || !known.some(f => !f.pin && f.kind === 'mod');
    pick.hidden = link.readOnly || !manual || !pickFiles;
    if (pickFiles) {
      info.textContent = archive ? `Вместе со ссылкой отправьте ZIP: ${archive}` : manual ? 'Для локальных файлов нужен ZIP отправителя или отдельные JAR/ZIP с тем же SHA-512.' : 'При установке проекты, версии и хеши сверяются с каталогами.';
    } else {
      info.textContent = pack.files.length ? 'Настольный лаунчер покажет имена и размеры каталожных файлов перед установкой.' : '';
    }
    action.textContent = link.readOnly ? 'Скопировать ссылку' : pickFiles ? 'Установить отдельную сборку' : 'Добавить в библиотеку';
    action.disabled = !link.readOnly && manual && !!pickFiles && !localFiles.length;
  }

  async function preview() {
    const input = link.value.trim();
    const request = revision;
    action.disabled = true;
    info.textContent = 'Читаем состав сборки…';
    try {
      const pack = await actions.preview(input);
      if (request !== revision || !visible()) return;
      showPack(input, pack);
    } catch (error) { if (request === revision) { info.textContent = String(error); action.disabled = !link.value.trim(); } }
  }

  function openImport(value = '') {
    mode = inlineHost && !inlineHost.hidden ? 'import' : 'dialog';
    if (mode === 'import') inlineHost!.append(form);
    else { dialog.append(form); dialog.showModal(); }
    title.textContent = 'Импорт по ссылке';
    title.hidden = mode === 'import';
    close.textContent = mode === 'import' ? 'Назад' : 'Закрыть';
    link.readOnly = false; link.value = value; reset();
    link.focus();
    if (value) void preview();
  }
  if (pickFiles) pick.onclick = async () => {
    const request = revision;
    try {
      const paths = await pickFiles();
      if (request !== revision || !visible()) return;
      if (paths.length) { localFiles = [...new Set([...localFiles, ...paths])]; action.disabled = false; info.textContent = `Выбрано файлов: ${localFiles.length}. Совпадения будут проверены по SHA-512.`; }
    } catch (error) { info.textContent = String(error); }
  };
  action.onclick = async () => {
    try {
      if (link.readOnly) {
        link.select();
        try { await navigator.clipboard.writeText(link.value); info.textContent = 'Ссылка скопирована.'; }
        catch { info.textContent = 'Ссылка выделена. Нажмите Ctrl+C, чтобы скопировать.'; }
      } else if (previewed?.link !== link.value.trim()) await preview();
      else {
        close.disabled = link.disabled = pick.disabled = action.disabled = true;
        info.textContent = pickFiles ? 'Проверяем каталоги и устанавливаем выбранные файлы…' : 'Добавляем сборку…';
        await actions.install(previewed.link, previewed.pack, localFiles);
        if (mode === 'import') { revision++; onImportBack?.(false); }
        else dialog.close();
      }
    } catch (error) { info.textContent = String(error); }
    finally { if (close.disabled) close.disabled = link.disabled = pick.disabled = action.disabled = false; }
  };

  async function share(id: string) {
    mode = 'share';
    dialog.append(form);
    title.textContent = 'Поделиться сборкой';
    title.hidden = false;
    close.textContent = 'Закрыть';
    link.readOnly = true; link.value = ''; reset(); dialog.showModal();
    const request = revision;
    info.textContent = 'Проверяем состав сборки…';
    try {
      const value = await actions.exportLink(id);
      if (request !== revision || !visible()) return;
      if (typeof value === 'string') { link.value = value; await preview(); }
      else { link.value = value.link; showPack(value.link, value.pack, value.archive); }
    } catch (error) { if (request === revision) info.textContent = String(error); }
  }

  return { share, openImport };
}

export function mountSharing(root: HTMLElement, install: (link: string, localFiles: string[]) => Promise<void>, onImportBack?: (restoreFocus?: boolean) => void) {
  const catalog = root.querySelector<HTMLDialogElement>('#catalog-dialog')!;
  const form = root.querySelector<HTMLElement>('#pack-form')!;
  const packDialog = root.querySelector<HTMLDialogElement>('#pack-dialog')!;
  const sharing = mountPackDialog(root, {
    preview: link => invoke('preview_pack', { link }),
    exportLink: id => invoke<SharedPack>('share_pack', { id }),
    async install(link, _pack, localFiles) {
      await install(link, localFiles);
      catalog.close();
      dialogFocusAfterImport();
    },
    pickFiles: () => invoke('pick_pack_files'),
  }, onImportBack);
  function dialogFocusAfterImport() {
    const focusCard = () => root.querySelector<HTMLButtonElement>('.instance-card[aria-pressed=true]')?.focus();
    if (packDialog.contains(form)) packDialog.addEventListener('close', focusCard, { once: true });
    else focusCard();
  }
  const open = root.querySelector<HTMLButtonElement>('#import-pack')!;
  open.hidden = false;

  const review = root.querySelector<HTMLDialogElement>('#mod-review')!;
  review.querySelector<HTMLButtonElement>('[data-close]')!.onclick = () => review.close();

  async function reviewMods(id: string) {
    const list = review.querySelector('ul')!, status = review.querySelector('[role=status]')!;
    review.dataset.instance = id; list.replaceChildren(); status.textContent = 'Проверяем SHA-512 и каталоги…'; review.showModal();
    try {
      const mods = await invoke<Review[]>('review_mods', { id });
      if (review.dataset.instance !== id || !review.open) return;
      status.textContent = mods.length ? '' : 'Включённых модов нет.';
      list.replaceChildren(...mods.map(mod => {
        const li = document.createElement('li');
        const details = document.createElement('details'), label = document.createElement('summary');
        label.textContent = `${mod.name} — ${mod.catalog?.source ?? (mod.trusted ? 'локальное доверие' : mod.changed ? 'файл из каталога был заменён' : 'не подтверждён каталогом')}`;
        details.append(label, `SHA-512: ${mod.sha512}`); li.append(details);
        if (!mod.catalog && !mod.trusted) {
          const trust = document.createElement('button'); trust.type = 'button'; trust.className = 'add-button'; trust.textContent = 'Доверять этому SHA-512';
          trust.onclick = async () => {
            trust.disabled = true;
            try { await invoke('trust_mod', {id, name: mod.name, sha512: mod.sha512}); label.textContent = `${mod.name} — локальное доверие`; trust.remove(); }
            catch (error) { status.textContent = String(error); trust.disabled = false; }
          };
          details.append(trust);
        }
        return li;
      }));
    } catch (error) { status.textContent = String(error); }
  }
  return { ...sharing, reviewMods };
}
