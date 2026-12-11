import { invoke } from '@tauri-apps/api/core';
import type { PlayInstance } from './play-screen';

type Pin = { source: 'modrinth' | 'curseforge'; project: string; version: string };
export type Pack = { name: string; minecraft: string; loader: NonNullable<PlayInstance['loader']> | null;
  files: {kind: 'mod' | 'shader' | 'resourcepack'; name: string; size: number; sha512: string; pin?: Pin | null}[] };
type Review = { name: string; sha512: string; catalog: Pin | null; trusted: boolean; changed: boolean };

type PackActions = {
  preview(link: string): Promise<Pack>;
  exportLink(id: string): Promise<string>;
  install(link: string, pack: Pack, localFiles: string[]): Promise<void>;
  pickFiles?: () => Promise<string[]>;
};

export function mountPackDialog(root: HTMLElement, actions: PackActions) {
  const dialog = root.querySelector<HTMLDialogElement>('#pack-dialog')!;
  const title = dialog.querySelector('h2')!;
  const link = dialog.querySelector('textarea')!;
  const summary = dialog.querySelector('#pack-summary')!;
  const files = dialog.querySelector('ul')!;
  const info = dialog.querySelector('[role=status]')!;
  const action = dialog.querySelector<HTMLButtonElement>('#pack-action')!;
  const pick = dialog.querySelector<HTMLButtonElement>('#pack-local')!;
  const close = dialog.querySelector<HTMLButtonElement>('[data-close]')!;
  const pickFiles = actions.pickFiles;
  let previewed: { link: string; pack: Pack } | undefined;
  let localFiles: string[] = [];
  let revision = 0;
  close.onclick = () => dialog.close();
  dialog.onclose = () => { if (!dialog.open) revision++; };
  dialog.oncancel = event => { if (close.disabled) event.preventDefault(); };

  function reset() {
    revision++;
    previewed = undefined;
    localFiles = [];
    summary.textContent = info.textContent = '';
    files.replaceChildren();
    pick.hidden = true;
    action.textContent = link.readOnly ? 'Скопировать ссылку' : 'Посмотреть состав';
    action.disabled = !link.value.trim();
  }
  link.oninput = reset;

  async function preview() {
    const input = link.value.trim();
    const request = revision;
    action.disabled = true;
    try {
      const pack = await actions.preview(input);
      if (request !== revision || !dialog.open) return;
      previewed = { link: input, pack };
      const bytes = pack.files.reduce((sum, f) => sum + f.size, 0);
      summary.textContent = `${pack.name} · Minecraft ${pack.minecraft} · ${pack.loader ? `${pack.loader.kind} ${pack.loader.version}` : 'Vanilla'} · Файлов: ${pack.files.length} (${(bytes / 1048576).toFixed(1)} МиБ)`;
      files.replaceChildren(...pack.files.map(f => {
        const li = document.createElement('li');
        const details = document.createElement('details'), label = document.createElement('summary');
        label.textContent = `${f.name} — ${f.pin ? `${f.pin.source} · ${f.pin.project} · ${f.pin.version}` : 'нужна локальная копия'}`;
        details.append(label, `SHA-512: ${f.sha512}`); li.append(details); return li;
      }));
      const manual = pack.files.some(f => !f.pin);
      pick.hidden = link.readOnly || !manual || !pickFiles;
      if (pickFiles) {
        info.textContent = manual ? 'Локальные файлы передаются отдельно. Получатель выбирает копии с тем же SHA-512; доверие к модам не переносится.' : 'Автор ссылки не подтверждён. При установке проекты, версии и хеши сверяются с каталогами.';
      } else {
        info.textContent = pack.files.length ? 'Файлы из ссылки можно установить в настольном лаунчере.' : '';
      }
      action.textContent = link.readOnly ? 'Скопировать ссылку' : pickFiles ? 'Установить отдельную сборку' : 'Добавить в библиотеку';
    } catch (error) { if (request === revision) info.textContent = String(error); }
    finally { if (request === revision) action.disabled = !link.value.trim(); }
  }

  function openImport(value = '') {
    title.textContent = 'Импорт по ссылке';
    link.readOnly = false; link.value = value; reset();
    dialog.showModal(); link.focus();
    if (value) void preview();
  }
  if (pickFiles) pick.onclick = async () => {
    try {
      const paths = await pickFiles();
      if (paths.length) { localFiles = [...new Set([...localFiles, ...paths])]; info.textContent = `Выбрано файлов: ${localFiles.length}. Совпадения будут проверены по SHA-512.`; }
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
        dialog.close();
      }
    } catch (error) { info.textContent = String(error); }
    finally { if (close.disabled) close.disabled = link.disabled = pick.disabled = action.disabled = false; }
  };

  async function share(id: string) {
    title.textContent = 'Поделиться сборкой';
    link.readOnly = true; link.value = ''; reset(); dialog.showModal();
    const request = revision;
    info.textContent = 'Проверяем состав сборки…';
    try {
      const value = await actions.exportLink(id);
      if (request !== revision || !dialog.open) return;
      link.value = value; await preview();
    } catch (error) { if (request === revision) info.textContent = String(error); }
  }

  return { share, openImport };
}

export function mountSharing(root: HTMLElement, install: (link: string, localFiles: string[]) => Promise<void>) {
  const sharing = mountPackDialog(root, {
    preview: link => invoke('preview_pack', { link }),
    exportLink: id => invoke('share_instance', { id }),
    async install(link, _pack, localFiles) {
      await install(link, localFiles);
      root.querySelector<HTMLDialogElement>('#catalog-dialog')!.close();
      dialogFocusAfterImport();
    },
    pickFiles: () => invoke('pick_pack_files'),
  });
  function dialogFocusAfterImport() {
    root.querySelector('#pack-dialog')!.addEventListener('close', () => {
      root.querySelector<HTMLButtonElement>('.instance-card[aria-pressed=true]')?.focus();
    }, { once: true });
  }
  const open = root.querySelector<HTMLButtonElement>('#import-pack')!;
  open.hidden = false;
  open.onclick = () => sharing.openImport();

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
