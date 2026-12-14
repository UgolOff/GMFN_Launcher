type FontTarget = 'title' | 'interface';
type FontChoice = string | File;

const preferences = 'gmfn-fonts';
const imported = new Map<FontTarget, FontFace>();

async function storedFont(target: FontTarget, choice?: FontChoice): Promise<FontChoice> {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open(preferences, 1);
    request.onupgradeneeded = () => { request.result.createObjectStore('choices'); };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  try {
    return await new Promise<FontChoice>((resolve, reject) => {
      const transaction = db.transaction('choices', choice === undefined ? 'readonly' : 'readwrite');
      const store = transaction.objectStore('choices');
      const request = choice === undefined ? store.get(target) : store.put(choice, target);
      transaction.oncomplete = () => {
        const saved = choice ?? request.result ?? '';
        // Legacy Blocky selections use the default font for their target.
        resolve(saved === 'Blocky' ? '' : saved);
      };
      transaction.onabort = () => reject(transaction.error);
    });
  } finally {
    db.close();
  }
}

async function loadFont(target: FontTarget, choice: FontChoice) {
  if (choice instanceof File) {
    if (choice.size > 32 * 1024 * 1024) throw new Error('Файл шрифта должен быть не больше 32 МиБ.');
    try {
      return await new FontFace(`gmfn-${target}-custom`, await choice.arrayBuffer()).load();
    } catch {
      throw new Error('Не удалось прочитать файл шрифта. Выберите TTF, OTF, WOFF или WOFF2.');
    }
  }
  if (choice === '' || choice === 'Ithaca' || choice === 'Inter') return choice;
  throw new Error('Неизвестный шрифт.');
}

function applyFont(target: FontTarget, font: string | FontFace) {
  const previous = imported.get(target);
  if (previous) document.fonts.delete(previous);
  if (typeof font === 'string') {
    imported.delete(target);
  } else {
    document.fonts.add(font);
    imported.set(target, font);
  }
  const root = document.documentElement;
  const family = typeof font === 'string' ? font : font.family;
  root.style.setProperty(`--${target}-font`, family);
  if (target === 'interface') root.dataset.interfaceFont = family || 'Ithaca';
}

export function mountFonts(root: HTMLElement) {
  const changes = new BroadcastChannel(preferences);
  return (['title', 'interface'] as const).map(target => {
    const row = root.querySelector(`[data-font="${target}"]`)!;
    const select = row.querySelector('select')!;
    const custom = select.querySelector<HTMLOptionElement>('[value=custom]')!;
    const browse = row.querySelector('button')!;
    const file = row.querySelector('input')!;
    const status = row.querySelector('.font-status')!;
    let saved: FontChoice = '', current: FontChoice = '';
    let savedFont: string | FontFace = '', currentFont: string | FontFace = '';
    let picking = false;

    function display(choice: FontChoice, font: string | FontFace) {
      current = choice;
      currentFont = font;
      applyFont(target, font);
      custom.hidden = typeof choice === 'string';
      custom.textContent = typeof choice === 'string' ? '' : choice.name;
      select.value = typeof choice === 'string' ? choice : custom.value;
    }

    async function change(choice?: FontChoice) {
      picking = choice !== undefined;
      select.disabled = browse.disabled = true;
      try {
        const next = choice ?? await storedFont(target);
        const font = await loadFont(target, next);
        if (choice === undefined) { saved = next; savedFont = font; }
        display(next, font);
        status.textContent = '';
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        status.textContent = choice === undefined ? `Не удалось загрузить шрифт: ${message}` : message;
        display(current, currentFont);
      } finally {
        picking = false;
        select.disabled = browse.disabled = false;
        select.dispatchEvent(new Event('input', { bubbles: true }));
      }
    }

    let pending = change();
    select.onchange = () => { if (select.value !== custom.value) pending = change(select.value); };
    browse.onclick = () => file.click();
    file.onchange = () => {
      const chosen = file.files?.[0];
      file.value = '';
      if (chosen) pending = change(chosen);
    };
    return {
      dirty: () => picking || current !== saved,
      async reset() { await pending; display(saved, savedFont); status.textContent = ''; },
      async save() {
        await pending;
        if (current === saved) return;
        await storedFont(target, current);
        saved = current; savedFont = currentFont;
        if (target === 'interface') changes.postMessage(target);
      },
    };
  });
}

export function watchInterfaceFont() {
  const changes = new BroadcastChannel(preferences);
  let revision = 0;
  async function refresh() {
    const current = ++revision;
    try {
      const choice = await storedFont('interface');
      const font = await loadFont('interface', choice);
      if (current === revision) applyFont('interface', font);
    } catch (error) {
      console.warn('Не удалось загрузить шрифт интерфейса', error);
    }
  }
  changes.onmessage = () => { void refresh(); };
  void refresh();
}
