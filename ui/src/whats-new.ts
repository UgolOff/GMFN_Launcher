import { invoke } from '@tauri-apps/api/core';
import { marked } from 'marked';

type ReleaseNotes = { version: string; name: string; body: string; url: string };

function renderMarkdown(body: string) {
  const template = document.createElement('template');
  template.innerHTML = marked.parse(body, { gfm: true, breaks: true, async: false }) as string;
  template.content.querySelectorAll(
    'script,style,iframe,object,embed,link,meta,img,picture,video,audio,source,form,input,button,textarea,select,svg,math',
  ).forEach(element => element.remove());
  for (const element of template.content.querySelectorAll('*')) {
    for (const attribute of [...element.attributes]) {
      const keep = (element.tagName === 'A' && attribute.name === 'href')
        || (element.tagName === 'CODE' && attribute.name === 'class');
      if (!keep) element.removeAttribute(attribute.name);
    }
  }
  for (const link of template.content.querySelectorAll<HTMLAnchorElement>('a[href]')) {
    const href = link.getAttribute('href')!;
    if (!/^https?:\/\//i.test(href) && !href.startsWith('#')) link.removeAttribute('href');
    else {
      link.setAttribute('rel', 'noreferrer');
    }
  }
  return template.content;
}

export function mountWhatsNew(root: HTMLElement) {
  const triggers = root.querySelectorAll<HTMLButtonElement>('#open-whats-new');
  const dialog = root.querySelector<HTMLDialogElement>('#whats-new-dialog');
  if (!triggers.length || !dialog) return;
  const release = dialog.querySelector<HTMLElement>('#whats-new-release')!;
  const body = dialog.querySelector<HTMLElement>('#whats-new-body')!;
  const github = dialog.querySelector<HTMLButtonElement>('#whats-new-link')!;
  const timeline = dialog.querySelector<HTMLElement>('#whats-new-timeline')!;
  const older = dialog.querySelector<HTMLButtonElement>('#release-older')!;
  const newer = dialog.querySelector<HTMLButtonElement>('#release-newer')!;
  const bannerTitle = root.querySelector<HTMLElement>('#whats-new-banner-title');
  let notes: ReleaseNotes[] = [];
  let loading = false;
  let selected = -1;
  let transition: Animation | undefined;
  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

  function show(index: number) {
    const note = notes[index];
    if (!note) return;
    const previous = selected;
    selected = index;
    older.disabled = index === 0;
    newer.disabled = index === notes.length - 1;
    for (const node of timeline.querySelectorAll<HTMLButtonElement>('.release-node')) {
      const active = Number(node.dataset.index) === index;
      node.setAttribute('aria-pressed', String(active));
      if (active) {
        const bounds = node.getBoundingClientRect();
        const viewport = timeline.getBoundingClientRect();
        const offset = bounds.left < viewport.left ? bounds.left - viewport.left : Math.max(0, bounds.right - viewport.right);
        if (offset) timeline.scrollBy({ left: offset, behavior: previous === -1 || reducedMotion.matches ? 'instant' : 'smooth' });
      }
    }
    if (previous === index) return;
    const title = note.name.trim();
    const description = title.replace(/^v(?=\d)/i, '') === note.version ? '' : title;
    release.textContent = note.version
      ? [`Версия ${note.version}`, description].filter(Boolean).join(' · ')
      : title || 'Последняя версия';
    body.replaceChildren(renderMarkdown(note.body || 'Описание изменений не опубликовано.'));
    body.scrollTop = 0;
    transition?.cancel();
    if (previous !== -1 && !reducedMotion.matches) {
      transition = body.animate([
        { opacity: .35, transform: `translateX(${index > previous ? 9 : -9}px)` },
        { opacity: 1, transform: 'translateX(0)' },
      ], { duration: 180, easing: 'ease-out' });
    }
    github.dataset.url = note.url;
    github.hidden = !note.url;
  }
  older.onclick = () => show(selected - 1);
  newer.onclick = () => show(selected + 1);

  function node(index: number, version: string) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'release-node';
    button.dataset.index = String(index);
    button.setAttribute('aria-pressed', 'false');
    button.setAttribute('aria-label', `Версия ${version}`);
    button.title = version;
    button.append(document.createElement('span'));
    button.firstElementChild!.className = 'release-dot';
    const label = document.createElement('span');
    label.className = 'release-label';
    label.textContent = version;
    button.append(label);
    button.addEventListener('click', () => show(index));
    return button;
  }

  function load() {
    if (notes.length || loading) return;
    loading = true;
    release.textContent = 'Загружаем список изменений с GitHub…';
    body.replaceChildren();
    timeline.replaceChildren();
    github.hidden = true;
    void invoke<ReleaseNotes[]>('release_notes').then(list => {
      notes = list.reverse();
      const latest = notes.at(-1);
      timeline.replaceChildren(...notes.map((note, index) => node(index, note.version || note.name || `Версия ${index + 1}`)));
      if (bannerTitle && latest?.version) bannerTitle.textContent = `Что нового в ${latest.version}`;
      if (notes.length) {
        show(notes.length - 1);
      } else release.textContent = 'Список изменений пока пуст.';
    }).catch(error => {
      release.textContent = 'Не удалось получить список изменений.';
      body.textContent = String(error);
      github.hidden = true;
    }).finally(() => { loading = false; });
  }

  for (const trigger of triggers) {
    trigger.addEventListener('click', () => {
      dialog.showModal();
      load();
      if (selected !== -1) show(selected);
    });
  }

  const open = async (url: string | undefined) => {
    if (!url) return;
    try { await invoke('open_release_page', { url }); }
    catch (error) { release.textContent = String(error); }
  };
  github.addEventListener('click', () => { void open(github.dataset.url); });
  body.addEventListener('click', event => {
    const link = (event.target as Element).closest<HTMLAnchorElement>('a[href]');
    if (!link) return;
    event.preventDefault();
    void open(link.href);
  });
}
