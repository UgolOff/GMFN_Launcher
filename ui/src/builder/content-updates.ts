import { Channel, invoke } from '@tauri-apps/api/core';
import type { PlayInstance } from '../play-screen';
import type { ContentKind } from './modrinth';

type Version = { id: string; label: string; date: string; stable: boolean };
type Current = { kind: ContentKind; fileName: string; source: 'modrinth' | 'curseforge'; label: string };
type Update = { current: Current; target: Version; rollback?: boolean };
export type Progress = { stage: string; completed: number; total: number; file?: { name: string; completed: number; total: number } };
export type Report = { updates: Update[]; warnings: string[]; unknown: number };
type Result = 'cancel' | 'skip' | 'updated';
const kinds = { mod: 'Мод', resourcepack: 'Ресурспак', shader: 'Шейдер' };
const sources = { modrinth: 'Modrinth', curseforge: 'CurseForge' };

export function downloadRows(doc: Document) {
  const list = doc.createElement('div');
  list.className = 'addon-download-files';
  const rows = new Map<string, HTMLProgressElement>();
  function update(file: NonNullable<Progress['file']>) {
    let bar = rows.get(file.name);
    if (!bar) {
      const label = doc.createElement('label');
      bar = doc.createElement('progress');
      label.append(file.name, bar);
      list.prepend(label);
      list.scrollTop = 0;
      rows.set(file.name, bar);
    }
    bar.max = file.total;
    bar.value = file.completed;
  }
  return { list, update };
}

async function apply(id: string, selected: Update[], onProgress: (event: Progress) => void) {
  const items = selected.map(({ current, target }) => ({ current, version: target.id }));
  const progress = new Channel(onProgress);
  try { await invoke('apply_content_versions', { id, items, progress }); }
  finally { progress.onmessage = () => {}; }
}

export async function scanAddons(id: string, automatic: boolean, onProgress?: (event: Progress) => void): Promise<Report> {
  const progress = new Channel<Progress>(onProgress);
  try {
    return await invoke<Report>('content_updates', { id, beforeLaunch: automatic, progress });
  } catch (error) {
    return { updates: [], warnings: [String(error)], unknown: 0 };
  } finally {
    progress.onmessage = () => {};
  }
}

export async function checkAddons(root: HTMLElement, instance: PlayInstance, launchProgress?: (event: Progress) => void, repair?: Report): Promise<Result> {
  const panel = document.createElement('dialog');
  panel.className = 'addon-updates';
  panel.setAttribute('aria-label', 'Обновления дополнений');
  panel.innerHTML = `<form>
    <h2>Обновления дополнений</h2><p></p><div class="addon-list"></div>
    <p role="status">Проверяем моды, ресурспаки и шейдеры…</p>
    <footer><button class="add-button" type="button">${launchProgress ? 'Отмена' : 'Закрыть'}</button>
    <button class="add-button" type="button"${launchProgress ? '' : ' hidden'}>Играть без изменений</button>
    <button class="launch-button" type="button" hidden>Обновить всё</button></footer></form>`;
  const [cancel, skip, save] = panel.querySelectorAll('button');
  const status = panel.querySelector<HTMLElement>('[role=status]')!;
  if (repair) {
    const title = 'Несовместимые версии модов';
    panel.setAttribute('aria-label', title);
    panel.querySelector('h2')!.textContent = title;
    cancel.textContent = 'Отмена';
  }
  let rows: ReturnType<typeof downloadRows> | undefined;
  const list = panel.querySelector<HTMLElement>('.addon-list')!;
  panel.querySelector('p')!.textContent = `${instance.name} · Minecraft ${instance.versionId}`;
  let busy = false;
  let closed = false;
  let resolveResult!: (value: Result) => void;
  const result = new Promise<Result>(resolve => { resolveResult = resolve; });
  const finish = (value: Result) => {
    closed = true;
    panel.close();
    panel.remove();
    resolveResult(value);
  };
  cancel.onclick = () => finish('cancel');
  skip.onclick = () => finish('skip');
  panel.querySelector('form')!.onsubmit = e => e.preventDefault();
  function show() {
    panel.oncancel = e => { e.preventDefault(); if (!busy) finish('cancel'); };
    root.append(panel);
    panel.showModal();
  }
  if (!launchProgress) show();
  const progress = (event: Progress) => {
    if (closed) return;
    launchProgress?.(event);
    status.textContent = event.stage;
    if (event.file) rows?.update(event.file);
  };
  const scan = repair ?? scanAddons(instance.id, !!launchProgress, progress);
  const report = await Promise.race([scan, result]);
  if (typeof report === 'string' || closed) return result;
  const { updates, warnings, unknown } = report;
  if (launchProgress) {
    if (!updates.length) return 'skip';
    launchProgress({ stage: 'Выберите изменения перед запуском', completed: 1, total: 1 });
    show();
  }
  if (unknown) warnings.push(`Не удалось распознать файлов: ${unknown}.`);
  status.textContent = [!updates.length && !warnings.length ? 'Обновлений нет.' : '', ...warnings].filter(Boolean).join(' ');
  if (!updates.length) return result;
  const all = document.createElement('label');
  all.innerHTML = '<input type="checkbox" checked>Выбрать всё';
  const master = all.querySelector('input')!;
  list.before(all);
  const boxes = updates.map(({ current, target, rollback }) => {
    const row = document.createElement('label');
    row.innerHTML = '<input type="checkbox" checked><span><strong></strong><small></small></span>';
    const disabled = current.fileName.endsWith('.disabled');
    row.querySelector('strong')!.textContent = current.fileName.replace(/\.disabled$/, '');
    row.querySelector('small')!.textContent = `${kinds[current.kind]} · ${sources[current.source]} · ${rollback ? 'Откат: ' : ''}${current.label} → ${target.label}${disabled ? ' · Отключён' : ''}`;
    list.append(row);
    return row.querySelector('input')!;
  });
  const selected = () => updates.filter((_, i) => boxes[i].checked);
  function refresh() {
    const n = selected().length;
    master.checked = n === updates.length;
    master.indeterminate = n > 0 && n < updates.length;
    save.disabled = !n || busy;
    save.textContent = repair ? `Заменить выбранные (${n})` : selected().some(item => item.rollback) ? `Применить (${n})` : n === updates.length ? `Обновить всё (${n})` : `Обновить выбранные (${n})`;
  }
  list.onchange = refresh;
  master.onchange = () => { for (const box of boxes) box.checked = master.checked; refresh(); };
  save.hidden = false;
  refresh();
  save.onclick = async () => {
    if (busy) return;
    busy = master.disabled = list.inert = cancel.disabled = skip.disabled = save.disabled = true;
    status.textContent = 'Скачиваем и проверяем файлы…';
    rows = downloadRows(document); status.after(rows.list);
    list.hidden = all.hidden = true;
    try {
      await apply(instance.id, selected(), progress);
      finish('updated');
    } catch (error) {
      status.textContent = String(error);
      rows?.list.remove();
      list.hidden = all.hidden = false;
      launchProgress?.({ stage: 'Дополнения не изменены', completed: 0, total: 0 });
      busy = master.disabled = list.inert = cancel.disabled = skip.disabled = false;
      refresh();
    }
  };
  return result;
}

export async function rollbackMod(doc: Document, id: string, fileName: string, name: string) {
  const dialog = doc.createElement('dialog');
  dialog.className = 'mod-rollback';
  dialog.setAttribute('aria-label', 'Откат версии мода');
  dialog.innerHTML = `<form method="dialog"><h2>Откат версии мода</h2><p></p>
    <select class="project-version-select" aria-label="Предыдущая версия" hidden></select><p role="status">Ищем совместимые версии…</p>
    <div class="dialog-actions"><button class="secondary">Отмена</button>
    <button class="action" type="button" disabled>Откатить</button></div></form>`;
  const [cancel, save] = dialog.querySelectorAll('button');
  const select = dialog.querySelector('select')!;
  const status = dialog.querySelector<HTMLElement>('[role=status]')!;
  const title = dialog.querySelector('p')!;
  title.textContent = name;
  doc.body.append(dialog);
  const closed = new Promise<boolean>(resolve => {
    dialog.onclose = () => { dialog.remove(); resolve(dialog.returnValue === 'updated'); };
  });
  dialog.oncancel = event => { if (cancel.disabled) event.preventDefault(); };
  dialog.showModal();
  void invoke<{current: Current; versions: Version[]}>('mod_history', { id, fileName }).then(({ current, versions }) => {
    if (!dialog.open) return;
    title.textContent = `${name} · ${sources[current.source]} · ${current.label}`;
    status.textContent = versions.length ? '' : 'Более ранних совместимых версий нет.';
    if (!versions.length) return;
    for (const v of versions) {
      const date = new Date(v.date).toLocaleDateString('ru-RU');
      select.add(new Option(`${v.label} · ${date}${v.stable ? '' : ' · Тестовая'}`, v.id));
    }
    select.hidden = save.disabled = false;
    save.onclick = async () => {
      const target = versions[select.selectedIndex];
      cancel.disabled = select.disabled = save.disabled = true;
      status.textContent = 'Скачиваем и проверяем файлы…';
      const rows = downloadRows(doc);
      status.after(rows.list);
      try {
        await apply(id, [{ current, target }], event => {
          status.textContent = event.stage;
          if (event.file) rows.update(event.file);
        });
        dialog.close('updated');
      }
      catch (error) { status.textContent = String(error); cancel.disabled = select.disabled = save.disabled = false; }
      finally { rows.list.remove(); }
    };
  }).catch(error => { status.textContent = String(error); });
  return closed;
}
