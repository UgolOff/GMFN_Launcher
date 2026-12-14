import { mountColors } from './colors';
import { mountFonts } from './fonts';
import { mountSeasonal } from './seasonal';

function mountLayout(root: HTMLElement, choiceId: string, panelId: string, storageKey: string) {
  const choice = root.querySelector<HTMLSelectElement>(`#${choiceId}`)!;
  const panel = root.querySelector<HTMLElement>(`#${panelId}`)!;
  try {
    choice.value = localStorage.getItem(storageKey) ?? choice.value;
    if (!choice.value) choice.selectedIndex = 0;
  } catch (error) { console.warn('Не удалось загрузить настройку вида', error); }
  let saved = choice.value;
  panel.dataset.layout = saved;
  choice.onchange = () => { panel.dataset.layout = choice.value; };
  return {
    dirty: () => saved !== choice.value,
    reset() { panel.dataset.layout = choice.value = saved; },
    save() { localStorage.setItem(storageKey, choice.value); saved = choice.value; },
  };
}

export function mountAppearance(root: HTMLElement) {
  const preferences = [
    mountSeasonal(root),
    mountColors(root), ...mountFonts(root),
    mountLayout(root, 'library-layout', 'play-panel', 'gmfn-library-layout'),
    mountLayout(root, 'builder-layout', 'instance-settings-dialog', 'gmfn-builder-layout'),
  ];
  return {
    dirty: () => preferences.some(p => p.dirty()),
    async save() { for (const p of preferences) if (p.dirty()) await p.save(); },
    async reset() { for (const p of preferences) if (p.dirty()) await p.reset(); },
  };
}
