import type { SeasonKind } from '../seasonal';
import './valley.css';

export function mountValley(root: HTMLElement) {
  const toolbar = document.createElement('div');
  toolbar.className = 'season-preview-tools';
  toolbar.innerHTML = `
    <select aria-label="Сезон в макете">
      <option value="auto">Авто</option><option value="winter">Зима</option>
      <option value="spring">Весна</option><option value="summer">Лето</option>
      <option value="autumn">Осень</option><option value="standard">Стандартный</option>
    </select>
    <select aria-label="Дата в макете">
      <option value="">Сегодня</option><option value="11-30">30 ноября</option>
      <option value="12-01">1 декабря</option><option value="01-07">7 января</option>
      <option value="01-08">8 января</option>
    </select>
    <label><input type="checkbox"> Шапки Санты</label>`;
  root.querySelector('#window-controls')!.before(toolbar);
  const [season, date] = toolbar.querySelectorAll('select');
  const hats = toolbar.querySelector('input')!;
  const actualHats = root.querySelector<HTMLInputElement>('#winter-hats')!;
  season.onchange = () => {
    const selector = season.value === 'standard' ? 'input[name="theme-mode"][value="standard"]'
      : '[data-season-pick="' + season.value + '"]';
    root.querySelector<HTMLElement>(selector)!.click();
  };
  date.onchange = () => {
    root.dataset.previewDate = date.value;
    actualHats.dispatchEvent(new Event('change'));
  };
  hats.onchange = () => actualHats.click();

  function refresh() {
    const current = root.dataset.season as SeasonKind;
    const standard = root.dataset.themeMode === 'standard';
    season.value = standard ? 'standard' : root.querySelector<HTMLElement>('[data-season-pick][aria-pressed="true"]')!.dataset.seasonPick!;
    hats.checked = actualHats.checked;
    hats.parentElement!.hidden = standard || current !== 'winter';
    date.hidden = standard;
  }
  new MutationObserver(refresh).observe(root, {
    attributes: true, attributeFilter: ['data-season','data-theme-mode','data-particles','data-hats'],
  });
  refresh();
}
