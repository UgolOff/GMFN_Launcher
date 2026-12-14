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
  const bannerTitle = root.querySelector<HTMLElement>('#whats-new-banner-title');
  let notes: ReleaseNotes[] = [];
  let loading = false;

  function show(index: number) {
    const note = notes[index];
    if (!note) return;
    for (const node of timeline.querySelectorAll<HTMLButtonElement>('.release-node')) {
      node.setAttribute('aria-pressed', String(Number(node.dataset.index) === index));
    }
    release.textContent = note.version ? `Версия ${note.version}` : 'Последняя версия';
    body.replaceChildren(renderMarkdown(note.body || 'Описание изменений не опубликовано.'));
    body.scrollTop = 0;
    github.dataset.url = note.url;
    github.hidden = !note.url;
  }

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
    const tip = document.createElement('span');
    tip.className = 'release-tooltip';
    tip.textContent = version;
    button.append(tip);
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
        timeline.scrollLeft = timeline.scrollWidth;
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
