const storageKey = 'gmfn-colors';

function luminance(hex: string) {
  const [red, green, blue] = hex.slice(1).match(/../g)!.map((pair) => {
    const channel = parseInt(pair, 16) / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return red * 0.2126 + green * 0.7152 + blue * 0.0722;
}

function applyAccent(hex: string) {
  const light = luminance(hex);
  const style = document.documentElement.style;
  style.setProperty('--accent', hex);
  style.setProperty('--on-accent', light > 0.179 ? '#000' : '#fff');
  style.setProperty('--highlight', light >= 0.42 ? hex : 'color-mix(in srgb, var(--accent), white 68%)');
}

export function applySavedAccent() {
  try {
    const accent = localStorage.getItem(storageKey)?.split(',')[1] ?? '';
    if (/^#[0-9a-f]{6}$/i.test(accent)) applyAccent(accent);
  } catch (error) { console.warn('Не удалось загрузить цвета лаунчера', error); }
}

export function mountColors(root: HTMLElement) {
  const titlebar = root.querySelector<HTMLInputElement>('#titlebar-color')!;
  const accent = root.querySelector<HTMLInputElement>('#accent-color')!;
  const outline = root.querySelector<HTMLInputElement>('#outline-color')!;
  const heading = root.querySelector<HTMLInputElement>('#heading-color')!;
  const showOutline = root.querySelector<HTMLInputElement>('#show-outline')!;
  const colors = [titlebar, accent, outline, heading];
  const switches = [showOutline];
  const style = document.documentElement.style;
  // Обводка задаётся на самом лаунчере: сезонные стили переопределяют переменную ниже :root.
  const outlineStyle = root.style;
  let customHeading = false;

  function apply() {
    const titlebarText = luminance(titlebar.value) > 0.179 ? '#000000' : '#ffffff';
    if (!customHeading) heading.value = titlebarText;
    style.setProperty('--titlebar', titlebar.value);
    style.setProperty('--on-titlebar', titlebarText);
    style.setProperty('--heading-color', heading.value);
    const outlineValue = showOutline.checked ? outline.value : 'transparent';
    style.setProperty('--window-outline', outlineValue);
    outlineStyle.setProperty('--window-outline', outlineValue);
    applyAccent(accent.value);
    outline.disabled = !showOutline.checked;
  }

  function values() {
    const hex = colors.map(input => input === heading && !customHeading ? '' : input.value);
    return [...hex, ...switches.map(input => input.checked ? '1' : '0')].join(',');
  }

  function restore(value: string) {
    const saved = value.split(',');
    colors.forEach((input, index) => {
      const valid = /^#[0-9a-f]{6}$/i.test(saved[index] ?? '');
      input.value = valid ? saved[index] : input.defaultValue;
      if (input === heading) customHeading = valid;
    });
    switches.forEach((input, index) => { input.checked = saved[colors.length + index] !== '0'; });
    apply();
  }
  try {
    restore(localStorage.getItem(storageKey) ?? '');
  } catch (error) {
    console.warn('Не удалось загрузить цвета лаунчера', error);
    apply();
  }
  let saved = values();

  for (const input of colors) {
    input.oninput = input.onchange = () => {
      if (input === heading) customHeading = true;
      apply();
    };
  }
  for (const input of switches) input.onchange = apply;
  const defaults = root.querySelector<HTMLButtonElement>('#reset-colors')!;
  defaults.onclick = () => {
    restore('');
    defaults.dispatchEvent(new Event('input', { bubbles: true }));
  };
  return {
    dirty: () => values() !== saved,
    reset: () => restore(saved),
    save() { const value = values(); localStorage.setItem(storageKey, value); saved = value; },
  };
}
