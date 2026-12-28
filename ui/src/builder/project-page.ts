import { marked } from 'marked';
import type { ProjectImage } from './modrinth';

type Page = { body: string; format: 'markdown' | 'html'; images?: ProjectImage[] };
type OpenLink = (url: string) => void;
const tags = new Set([
  'a', 'abbr', 'b', 'blockquote', 'br', 'caption', 'code', 'dd', 'del', 'details', 'div',
  'dl', 'dt', 'em', 'figcaption', 'figure', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'hr',
  'i', 'img', 'kbd', 'li', 'ol', 'p', 'pre', 's', 'small', 'span', 'strong', 'sub', 'summary',
  'sup', 'table', 'tbody', 'td', 'th', 'thead', 'tr', 'u', 'ul',
]);
const imageHosts = new Set(['cdn.modrinth.com', 'media.forgecdn.net', 'edge.forgecdn.net', 'mediafilez.forgecdn.net']);
const linkHosts = new Set(['modrinth.com', 'www.curseforge.com']);

function httpsUrl(value: string | null, base: string) {
  if (!value) return;
  try {
    const url = new URL(value, base);
    if (url.protocol === 'https:' && !url.username && !url.password && !url.port) return url;
  } catch { /* Invalid addresses are omitted. */ }
}

export async function showProjectPage(
  target: HTMLElement, base: string, load: () => Promise<Page>, signal: AbortSignal, openLink?: OpenLink,
) {
  const doc = target.ownerDocument;
  const status = doc.createElement('p');
  status.setAttribute('role', 'status');
  status.textContent = 'Загружаем страницу проекта…';
  target.replaceChildren(status);
  try {
    const page = await load();
    if (signal.aborted) return;
    const article = doc.createElement('article');
    const template = doc.createElement('template');
    template.innerHTML = page.format === 'markdown' ? marked.parse(page.body, { async: false }) : page.body;

    function image(value: string | null, alt: string) {
      const url = httpsUrl(value, base);
      if (!url || !imageHosts.has(url.hostname)) return;
      const img = doc.createElement('img');
      img.alt = alt;
      img.loading = 'lazy';
      img.decoding = 'async';
      img.referrerPolicy = 'no-referrer';
      img.src = url.href;
      img.onerror = () => { img.hidden = true; };
      return img;
    }

    // Copy only supported elements from the inert template into the visible document.
    function copy(from: Node, to: Node) {
      for (const child of from.childNodes) {
        if (child.nodeType === Node.TEXT_NODE) {
          to.appendChild(doc.createTextNode(child.textContent ?? ''));
          continue;
        }
        if (child.nodeType !== Node.ELEMENT_NODE) continue;
        const element = child as Element;
        const tag = element.localName;
        if (element.namespaceURI !== 'http://www.w3.org/1999/xhtml' || !tags.has(tag)) continue;
        if (tag === 'img') {
          const img = image(element.getAttribute('src'), element.getAttribute('alt') ?? '');
          if (img) to.appendChild(img);
          continue;
        }
        const href = tag === 'a' ? httpsUrl(element.getAttribute('href'), base) : undefined;
        const enabledLink = href && (!openLink || linkHosts.has(href.hostname));
        const node = doc.createElement(tag === 'a' && !enabledLink ? 'span' : tag);
        if (node instanceof doc.defaultView!.HTMLAnchorElement && href) {
          node.href = href.href;
          node.target = '_blank';
          node.rel = 'noopener noreferrer';
          if (openLink) node.onclick = event => { event.preventDefault(); openLink(href.href); };
        }
        copy(child, node);
        to.appendChild(node);
      }
    }
    copy(template.content, article);
    const gallery = doc.createElement('div');
    gallery.className = 'project-page-gallery';
    for (const item of page.images ?? []) {
      const img = image(item.url, item.title || item.description || 'Скриншот проекта');
      if (!img) continue;
      const figure = doc.createElement('figure');
      figure.append(img);
      if (item.title || item.description) {
        const caption = doc.createElement('figcaption');
        caption.textContent = [item.title, item.description].filter(Boolean).join(' · ');
        figure.append(caption);
      }
      gallery.append(figure);
    }
    target.replaceChildren();
    if (article.textContent?.trim() || article.querySelector('img')) target.append(article);
    if (gallery.childElementCount) {
      const heading = doc.createElement('h3');
      heading.textContent = 'Галерея';
      target.append(heading, gallery);
    }
    if (!target.childElementCount) {
      status.textContent = 'На сайте нет полного описания или скриншотов.';
      target.append(status);
    }
  } catch {
    if (signal.aborted) return;
    status.textContent = 'Не удалось загрузить страницу проекта. Её можно открыть на сайте.';
  }
}
