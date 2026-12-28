import { loaderNames, versionLabel, type PlayInstance } from '../play-screen';
import './preview.css';

const previewUrl = import.meta.env.DEV ? new URL('../../../demo/build-editor/index.html', import.meta.url).href : '';
const customInterfaceFamily = 'gmfn-interface-custom';

export function mountBuildEditor(root: HTMLElement, getDefaultMemory: () => string, connect?: (frame: HTMLIFrameElement, instance: PlayInstance) => void) {
  const play = root.querySelector<HTMLElement>('#play-panel')!;
  const list = play.querySelector('#instance-list')!;
  const layout = root.querySelector<HTMLSelectElement>('#builder-layout')!;
  const settingsButton = play.querySelector<HTMLButtonElement>('#open-instance-settings')!;

  const editor = document.createElement('div');
  editor.id = 'demo-build-editor';
  editor.hidden = true;
  play.append(editor);
  settingsButton.removeAttribute('aria-haspopup');
  settingsButton.setAttribute('aria-controls', editor.id);

  const frames = new Map<string, HTMLIFrameElement>();
  let active: HTMLIFrameElement | undefined;
  let openedFromSettingsButton = false;

  function syncSettings() {
    if (!active) return;
    active.dataset.defaultMemory = getDefaultMemory();
    const page = active.contentDocument?.documentElement;
    if (!page?.hasAttribute('data-embedded')) return;

    const theme = getComputedStyle(root);
    page.style.fontFamily = theme.fontFamily;
    page.style.fontSynthesisWeight = theme.fontSynthesisWeight;
    page.style.letterSpacing = theme.letterSpacing;
    page.style.wordSpacing = theme.wordSpacing;

    const fonts = page.ownerDocument.fonts;
    const customFont = [...document.fonts].find(font => font.family === customInterfaceFamily);
    for (const font of fonts) {
      if (font.family === customInterfaceFamily && font !== customFont) fonts.delete(font);
    }
    if (customFont) fonts.add(customFont);

    page.style.setProperty('--launcher-accent', theme.getPropertyValue('--accent'));
    page.style.setProperty('--launcher-on-accent', theme.getPropertyValue('--on-accent'));
    page.style.setProperty('--launcher-outline', theme.getPropertyValue('--surface-outline'));
    page.style.setProperty('--launcher-active-outline', theme.getPropertyValue('--active-outline'));
    page.dataset.layout = layout.value;
    active.contentWindow!.dispatchEvent(new Event('gmfn-memory-change'));
  }

  function focusEditor(frame: HTMLIFrameElement) {
    if (!play.hidden) (frame.contentDocument?.getElementById('pack-name') ?? frame).focus();
  }

  function open(instance: PlayInstance, section: 'general' | 'catalog' = 'general') {
    openedFromSettingsButton = document.activeElement === settingsButton;
    let frame = frames.get(instance.id);
    if (!frame) {
      frame = document.createElement('iframe');
      frame.className = 'demo-build-editor-frame';
      frame.title = `Настройки сборки «${instance.name}»`;
      Object.assign(frame.dataset, {
        instanceId: instance.id,
        name: instance.name,
        version: instance.versionId,
        target: `Minecraft ${versionLabel(instance)}`,
        loader: instance.loader?.kind ?? '',
        loaderName: instance.loader ? loaderNames[instance.loader.kind] : 'Vanilla',
        section,
        defaultMemory: getDefaultMemory(),
      });
      frame.addEventListener('load', event => {
        connect?.(frame!, instance);
        if (event.currentTarget !== active || !active) return;
        syncSettings();
        focusEditor(active);
      });
      frame.addEventListener('gmfn-back-to-library', event => {
        if (event.currentTarget !== active || !active) return;
        active.hidden = true;
        active = undefined;
        editor.hidden = true;
        play.classList.remove('demo-editing-build');
        const card = list.querySelector<HTMLButtonElement>(`button[data-instance-id="${CSS.escape(instance.id)}"]`);
        const focus = openedFromSettingsButton ? settingsButton : card ?? play;
        focus.focus();
      });
      frame.src = connect ? './editor.html' : previewUrl;
      frames.set(instance.id, frame);
      editor.append(frame);
    }

    frame.dataset.name = instance.name;
    frame.title = `Настройки сборки «${instance.name}»`;
    if (active) active.hidden = true;
    active = frame;
    frame.hidden = false;
    play.classList.add('demo-editing-build');
    editor.hidden = false;
    syncSettings();
    focusEditor(frame);
  }

  const fontObserver = new MutationObserver(syncSettings);
  fontObserver.observe(document.documentElement, { attributeFilter: ['data-interface-font'] });

  function clear() {
    active = undefined;
    frames.clear(); editor.replaceChildren(); editor.hidden = true; play.classList.remove('demo-editing-build');
  }
  function close() { active?.dispatchEvent(new Event('gmfn-back-to-library')); }
  return { open, syncSettings, clear, close };
}
