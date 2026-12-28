import { demoLibrary } from '../demo-data';
import { loaderNames, type PlayInstance } from '../play-screen';
import { mountTabs } from '../tabs';
import { drawHead, loadSkin, mountSkinPreview } from './skin-preview';
import { mountDemoStatistics } from './statistics';
import { mountSettingsBanner } from './settings-banner';
import { ChartNoAxesColumn, createElement, Folder, Gamepad, Maximize, Monitor, Palette, Settings2 } from 'lucide';
import { mountDemoWardrobe, type DemoAccount } from './wardrobe';
import markup from './preview.html?raw';
import './preview.css';

function mountMemoryScale(panel: HTMLElement, scale: HTMLElement) {
  const slider = panel.querySelector<HTMLInputElement>('#default-memory-slider')!;
  const memory = panel.querySelector<HTMLInputElement>('#default-memory')!;
  const ticks = scale.querySelectorAll<HTMLElement>('.demo-memory-ticks span');
  const compact = new Intl.NumberFormat('ru', { notation: 'compact', maximumFractionDigits: 1 });
  slider.before(scale);
  scale.prepend(slider);

  function paintScale() {
    const min = Number(slider.min);
    const max = Number(slider.max);
    const width = max - min;
    const quarters = [0.25, 0.5, 0.75].map(fraction => Math.round((min + width * fraction) / 4096) * 4096);
    const values = [min, ...quarters, max];
    for (const [index, tick] of ticks.entries()) {
      const value = values[index];
      tick.textContent = value < 100_000 ? String(value) : compact.format(value);
      tick.style.setProperty('--tick-position', `${100 * (value - min) / width}%`);
    }
    scale.style.setProperty('--memory-fill', slider.style.getPropertyValue('--memory-fill'));
    slider.setAttribute('aria-valuetext', `${slider.value} МиБ`);
  }

  slider.addEventListener('input', paintScale);
  memory.addEventListener('input', paintScale);
  paintScale();
}

function groupSettings(panel: HTMLElement, fragment: DocumentFragment) {
  const form = panel.querySelector('#settings-form')!;
  const groups = fragment.querySelector('.demo-settings-groups')!;
  for (const grid of groups.querySelectorAll<HTMLElement>('[data-settings-cards]')) {
    for (const heading of grid.dataset.settingsCards!.split(' ')) {
      grid.append(form.querySelector(`[aria-labelledby="${heading}"]`)!);
    }
  }
  form.querySelector('.library-heading')!.remove();
  form.setAttribute('aria-labelledby', 'demo-settings-title');
  form.querySelector('.panel-cards')!.replaceWith(groups);
  form.before(fragment.querySelector('.demo-settings-search')!, fragment.querySelector('.demo-settings-nav')!);

  const nav = panel.querySelector('.demo-settings-nav')!;
  for (const [index, icon] of [Gamepad, Palette, Folder, ChartNoAxesColumn].entries()) {
    const svg = createElement(icon);
    svg.setAttribute('aria-hidden', 'true');
    nav.children[index].prepend(svg);
  }
  const windowChoices = form.querySelectorAll('.window-mode-choices span');
  for (const [index, icon] of [Settings2, Monitor, Maximize].entries()) {
    const svg = createElement(icon);
    svg.setAttribute('aria-hidden', 'true');
    windowChoices[index].prepend(svg);
  }

  const data = fragment.querySelector('[aria-labelledby="demo-data-settings"]')!;
  data.append(panel.querySelector('#directory-form')!);
  panel.append(data, fragment.querySelector('.demo-statistics')!);
}

function mountSettingsSearch(panel: HTMLElement) {
  const input = panel.querySelector<HTMLInputElement>('#demo-settings-search')!;
  const status = panel.querySelector('.demo-settings-search [role="status"]')!;
  const nav = panel.querySelector<HTMLElement>('.demo-settings-nav')!;
  const normalize = (text: string) => text.toLowerCase().replaceAll('ё', 'е');
  const groups = Array.from(panel.querySelectorAll<HTMLElement>('.demo-settings-group'), group => {
    const heading = group.querySelector('h2')!;
    const link = nav.querySelector<HTMLAnchorElement>(`a[href="#${heading.id}"]`)!;
    const cards = Array.from(group.querySelectorAll<HTMLElement>('.panel-card'))
      .filter(card => !group.contains(card.closest('[hidden]')))
      .map(card => ({ card, text: normalize(`${heading.textContent} ${card.textContent}`) }));
    return { group, link, cards };
  });

  function filterSettings() {
    const words = normalize(input.value).match(/\S+/g) ?? [];
    let count = 0;
    for (const { group, link, cards } of groups) {
      let visible = false;
      for (const { card, text } of cards) {
        const matches = words.every(word => text.includes(word));
        card.hidden = !matches;
        if (matches) {
          visible = true;
          count++;
        }
      }
      group.hidden = link.hidden = !visible;
    }
    nav.hidden = count === 0;
    status.textContent = words.length ? (count ? `Найдено: ${count}` : 'Ничего не найдено.') : '';
  }

  input.addEventListener('input', filterSettings);
  filterSettings();
}

export function decorateVersionCards(root: HTMLElement, instances: readonly PlayInstance[], template: HTMLTemplateElement) {
  for (const card of root.querySelectorAll<HTMLButtonElement>('#instance-list button[data-instance-id]')) {
    if (card.querySelector('.demo-card-meta')) continue;
    const instance = instances.find(({ id }) => id === card.dataset.instanceId);
    if (!instance) continue;

    const loaderName = instance.loader ? loaderNames[instance.loader.kind] : 'Vanilla';
    const details = template.content.cloneNode(true) as DocumentFragment;
    const loader = details.querySelector('.demo-card-loader')!;
    const meta = details.querySelector('.demo-card-meta')!;
    const chip = meta.querySelector('.demo-card-chip')!;
    loader.textContent = loaderName;
    chip.textContent = loaderName;
    chip.toggleAttribute('data-modded', !!instance.loader);
    chip.setAttribute('aria-hidden', 'true');
    card.querySelector('.card-thumbnail')!.append(loader);
    card.querySelector('.card-caption')!.append(meta);
  }
}

export function mountLauncherLayout(root: HTMLElement, onAccountTabChange?: (panelId: string) => void) {
  const fragment = document.createRange().createContextualFragment(markup);
  const accountHero = fragment.querySelector<HTMLElement>('.demo-account-banner')!;
  const profiles = fragment.querySelector<HTMLElement>('.demo-profiles')!;
  const settingsPanel = root.querySelector<HTMLElement>('#settings-panel')!;
  const accountsPanel = root.querySelector<HTMLElement>('#accounts-panel')!;
  const settingsBanner = fragment.querySelector<HTMLElement>('.demo-settings-banner')!;
  settingsPanel.querySelector('.section-hero')!.replaceWith(settingsBanner);
  mountSettingsBanner(settingsBanner);
  groupSettings(settingsPanel, fragment);
  mountMemoryScale(settingsPanel, fragment.querySelector<HTMLElement>('.demo-memory-scale')!);
  mountSettingsSearch(settingsPanel);
  accountsPanel.replaceChildren(accountHero, profiles);
  root.append(fragment.querySelector('.demo-icons')!);
  root.classList.add('launcher-demo');
  root.querySelector('#open-instance-settings')!.prepend(root.querySelector('#open-settings svg')!.cloneNode(true));
  const mainTabs = root.querySelector('.nav-tabs')!;
  mainTabs.prepend(root.querySelector('#open-play')!);
  mainTabs.append(root.querySelector('#open-settings')!);
  const showAccountType = mountTabs(profiles.querySelector<HTMLElement>('.demo-account-tabs')!, onAccountTabChange);
  const cardDetails = fragment.querySelector<HTMLTemplateElement>('#demo-card-details')!;
  return { accountHero, profiles, settingsPanel, accountsPanel, cardDetails, showAccountType };
}

export async function mountLauncherDemo(root: HTMLElement, getInstances: () => readonly PlayInstance[]) {
  const [steve, alex, taiga, polar] = await Promise.all([
    // Steve and Alex use the Minecraft 1.21.4 atlases (misode/mcmeta, 1.21.4-assets).
    loadSkin('Стив', 'classic', new URL('./steve.png', import.meta.url)),
    loadSkin('Алекс', 'slim', new URL('./alex.png', import.meta.url)),
    loadSkin('Таёжный следопыт', 'classic', new URL('../../../assets/skins/taiga.png', import.meta.url)),
    loadSkin('Полярная лётчица', 'slim', new URL('../../../assets/skins/polar.png', import.meta.url)),
  ]);
  const baseSkins = { classic: steve, slim: alex };
  const accounts: DemoAccount[] = [
    { kind: 'microsoft', name: 'TaigaFox', model: taiga.model, skin: taiga },
    { kind: 'microsoft', name: 'PolarWing', model: polar.model, skin: polar },
    { kind: 'local', name: 'Builder', model: 'classic' },
    { kind: 'local', name: 'CaveScout', model: 'slim' },
  ];
  let selected = accounts[0];
  let wardrobeButton: HTMLButtonElement | undefined;
  let microsoftPanel: HTMLElement | undefined;
  function syncWardrobeButton() {
    if (wardrobeButton && microsoftPanel) {
      wardrobeButton.hidden = selected.kind !== 'microsoft' || microsoftPanel.hidden;
    }
  }

  const { accountHero, profiles, settingsPanel, accountsPanel, cardDetails } = mountLauncherLayout(root, syncWardrobeButton);
  microsoftPanel = profiles.querySelector<HTMLElement>('#demo-microsoft-panel')!;
  wardrobeButton = profiles.querySelector<HTMLButtonElement>('#demo-open-wardrobe')!;
  function decorateSamples() {
    decorateVersionCards(root, getInstances(), cardDetails);
    for (const sample of demoLibrary.instances.filter(item => item.loader)) {
      const chip = root.querySelector(`[data-instance-id="${sample.id}"] .demo-card-chip`);
      if (chip) { chip.textContent = '24 мода'; chip.removeAttribute('aria-hidden'); }
    }
  }
  decorateSamples();
  const sessionStatus = document.createElement('p');
  sessionStatus.className = 'demo-session-status';
  sessionStatus.setAttribute('role', 'status');
  root.querySelector('#play-panel .hero-actions')!.after(sessionStatus);
  const statistics = mountDemoStatistics(root, getInstances, sessionStatus);

  root.querySelector('#window-controls')!.remove();

  const portrait = mountSkinPreview(accountHero.querySelector('.demo-account-scene')!);
  const profileName = accountHero.querySelector('#demo-profile-name')!;
  const profileKind = accountHero.querySelector('#demo-profile-kind')!;
  const accountOption = profiles.querySelector<HTMLTemplateElement>('#demo-account-option')!;
  const rows = new Map<DemoAccount, HTMLLabelElement>();

  function appearance(account: DemoAccount) {
    return account.skin ?? baseSkins[account.model];
  }

  function choose(account: DemoAccount) {
    selected = account;
    rows.get(account)!.querySelector('input')!.checked = true;
    accountHero.dataset.kind = account.kind;
    profileName.textContent = account.name;
    profileKind.textContent = account.kind === 'microsoft'
      ? 'Лицензионный аккаунт'
      : account.kind === 'ely'
        ? 'Локальный аккаунт · Ely.by'
        : 'Локальный аккаунт';
    syncWardrobeButton();
    portrait.show(appearance(account), true);
  }

  function addRow(account: DemoAccount) {
    const row = accountOption.content.firstElementChild!.cloneNode(true) as HTMLLabelElement;
    const radio = row.querySelector('input')!;
    const head = row.querySelector('canvas')!;
    const microsoft = account.kind === 'microsoft';
    const hasSkinBadge = microsoft || account.kind === 'ely';
    head.hidden = !hasSkinBadge;
    row.querySelector<SVGElement>('.demo-account-avatar svg')!.toggleAttribute('hidden', hasSkinBadge);
    row.querySelector<SVGElement>('.demo-account-info svg')!.toggleAttribute('hidden', !hasSkinBadge);
    if (hasSkinBadge) row.querySelector('.demo-account-info use')!.setAttribute('href', microsoft ? '#demo-microsoft' : '#demo-ely');
    row.querySelector('strong')!.textContent = account.name;
    row.querySelector('small span')!.textContent = microsoft ? 'Лицензия' : account.kind === 'ely' ? 'Ely.by · со скином' : 'Без лицензии';
    if (hasSkinBadge) drawHead(head, appearance(account));
    radio.checked = account === selected;
    radio.onchange = () => choose(account);
    rows.set(account, row);
    profiles.querySelector(`#demo-${microsoft ? 'microsoft' : 'local'}-list`)!.append(row);
  }

  for (const account of accounts) addRow(account);
  syncWardrobeButton();

  const localForm = profiles.querySelector<HTMLFormElement>('#demo-nickname-form')!;
  localForm.onsubmit = event => {
    event.preventDefault();
    const name = localForm.querySelector('input')!.value;
    let account = accounts.find(profile => profile.kind === 'local' && profile.name.toLowerCase() === name.toLowerCase());
    if (!account) {
      account = { kind: 'local', name, model: 'classic' };
      accounts.push(account);
      addRow(account);
    }
    choose(account);
    localForm.reset();
    rows.get(account)!.querySelector('input')!.focus();
  };

  const elyForm = profiles.querySelector<HTMLFormElement>('#demo-ely-form')!;
  const elyStatus = profiles.querySelector<HTMLElement>('#ely-status')!;
  profiles.querySelector<HTMLButtonElement>('#open-ely-skins')!.onclick = () => {
    window.open('https://ely.by/skins', '_blank', 'noopener,noreferrer');
  };
  elyForm.onsubmit = event => {
    event.preventDefault();
    const name = elyForm.querySelector<HTMLInputElement>('#ely-login')!.value.trim().split('@')[0] || 'ElyPlayer';
    let account = accounts.find(profile => profile.kind === 'ely' && profile.name.toLowerCase() === name.toLowerCase());
    if (!account) {
      account = { kind: 'ely', name, model: polar.model, skin: polar };
      accounts.push(account);
      addRow(account);
    }
    choose(account);
    elyForm.reset();
    elyStatus.textContent = 'Демо-профиль Ely.by выбран.';
    rows.get(account)!.querySelector('input')!.focus();
  };

  const openWardrobe = mountDemoWardrobe(accounts, baseSkins, account => {
    const skin = appearance(account);
    if (account.kind === 'microsoft') drawHead(rows.get(account)!.querySelector('canvas')!, skin);
    if (account === selected && !accountsPanel.hidden) portrait.show(skin);
  });
  wardrobeButton.onclick = () => { if (selected.kind === 'microsoft') openWardrobe(selected); };

  function showTab(panelId: string) {
    if (panelId === accountsPanel.id) {
      accountsPanel.scrollTop = 0;
      choose(selected);
    } else {
      portrait.stop();
      if (panelId === settingsPanel.id) settingsPanel.scrollTop = 0;
    }
  }

  return {
    launchInstance: statistics.launchInstance,
    showTab,
    refreshLibrary() {
      decorateSamples();
      statistics.render();
    },
  };
}
