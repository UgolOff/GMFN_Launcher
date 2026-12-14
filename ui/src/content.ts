import type { ContentKind } from './builder/modrinth';
import type { PlayInstance } from './play-screen';

type ContentFile = { fileName: string; enabled: boolean };
export type ContentScope = { id: string; kind: ContentKind };
export type FileActions = {
  list(scope: ContentScope): Promise<ContentFile[]>;
  toggle(scope: ContentScope, fileName: string, enabled: boolean): Promise<ContentFile>;
  remove(scope: ContentScope, fileName: string): Promise<void>;
};

const sections = {
  mod: { title: 'Установленные моды', hint: 'Файлы из папки mods. Переключатель действует при следующем запуске.' },
  shader: { title: 'Установленные шейдеры', hint: 'Файлы из папки shaderpacks. Выберите шейдер в игре; для него нужен рендерер, например Iris.' },
  resourcepack: { title: 'Установленные ресурспаки', hint: 'Файлы из папки resourcepacks. Выберите наборы и их порядок в настройках игры.' },
};

export function mountInstalledContent(panel: HTMLElement, template: HTMLTemplateElement, actions?: FileActions) {
  const dialog = panel.closest('dialog')!;
  const title = panel.querySelector('#builder-installed-title')!;
  const hint = panel.querySelector('#builder-installed-hint')!;
  const list = panel.querySelector('#builder-installed-list')!;
  const status = panel.querySelector('#builder-files-status')!;
  const refresh = panel.querySelector<HTMLButtonElement>('#builder-refresh-files')!;
  const previewMods = [
    { fileName: 'iris-fabric-1.8.8+mc1.21.4.jar', enabled: false },
    { fileName: 'sodium-fabric-0.6.13+mc1.21.4.jar', enabled: true },
  ];
  const empty = 'В этой категории ещё нет установленных файлов.';
  let generation = 0;

  async function load(instance: PlayInstance, kind: ContentKind) {
    const scope = { id: instance.id, kind };
    const request = ++generation;
    const active = () => dialog.open && request === generation;
    title.textContent = sections[kind].title;
    hint.textContent = actions ? sections[kind].hint : 'Предпросмотр. Переключатели меняют только состояние на экране.';
    refresh.onclick = () => { void load(instance, kind); };
    refresh.disabled = true;
    list.replaceChildren();
    status.textContent = 'Читаем файлы сборки…';

    try {
      const files = actions ? await actions.list(scope) : kind === 'mod' && instance.loader ? previewMods : [];
      if (!active()) return;
      status.textContent = files.length ? '' : empty;
      for (const file of files) list.append(renderFile(file, scope, active));
    } catch (error) {
      if (active()) status.textContent = String(error);
    } finally {
      if (active()) refresh.disabled = false;
    }
  }

  function renderFile(file: ContentFile, scope: ContentScope, active: () => boolean) {
    const row = template.content.firstElementChild!.cloneNode(true) as HTMLLIElement;
    const toggle = row.querySelector('input')!;
    const state = row.querySelector('.builder-file-toggle span')!;
    const remove = row.querySelector<HTMLButtonElement>('[data-remove]')!;
    const name = file.fileName.replace(/\.disabled$/, '');
    row.querySelector('strong')!.textContent = name;
    toggle.setAttribute('aria-label', `Использовать ${name}`);
    remove.setAttribute('aria-label', `Удалить ${name}`);
    remove.hidden = !actions;

    function renderState() {
      toggle.checked = file.enabled;
      state.textContent = file.enabled ? 'Вкл.' : 'Выкл.';
    }

    renderState();
    toggle.onchange = async () => {
      const enabled = toggle.checked;
      const focused = document.activeElement === toggle;
      toggle.disabled = remove.disabled = true;
      try {
        if (actions) file = await actions.toggle(scope, file.fileName, enabled);
        else file.enabled = enabled;
        if (active()) status.textContent = file.enabled ? 'Файл включён.' : 'Файл отключён.';
      } catch (error) {
        if (active()) status.textContent = String(error);
      } finally {
        renderState();
        toggle.disabled = remove.disabled = false;
        if (active() && focused && document.activeElement === document.body) toggle.focus();
      }
    };
    if (actions) {
      remove.onclick = () => {
        remove.textContent = 'Подтвердить';
        remove.setAttribute('aria-label', `Подтвердить удаление ${name}`);
        remove.onclick = async () => {
          toggle.disabled = remove.disabled = true;
          try {
            await actions.remove(scope, file.fileName);
            if (!active()) return;
            row.remove();
            status.textContent = list.childElementCount ? `Удалено: ${name}.` : empty;
            if (!panel.hidden && document.activeElement === document.body) refresh.focus();
          } catch (error) {
            if (active()) status.textContent = String(error);
          } finally { toggle.disabled = remove.disabled = false; }
        };
      };
    }
    return row;
  }

  return load;
}
