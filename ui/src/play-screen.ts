import { loadBedrockArtwork, loadVanillaArtwork, loadVanillaBanner, type VanillaArtwork } from './vanilla-artwork';

export type PlayInstance = {
  id: string;
  name: string;
  versionId: string;
  bannerUrl?: string | null;
  thumbnailUrl?: string | null;
  catalogPack?: { source: 'modrinth' | 'curseforge'; project: string; version: string };
  loader?: { kind: 'fabric' | 'quilt' | 'forge' | 'neoforge'; version: string } | null;
  pinned?: boolean;
};

export type PlayState = {
  bedrock?: boolean;
  preview?: boolean;
  instances: readonly PlayInstance[];
  selectedInstance: string | null;
  launchBusy?: boolean;
};

export const loaderNames = { fabric: 'Fabric', forge: 'Forge', neoforge: 'NeoForge', quilt: 'Quilt' };

export function versionLabel(instance: PlayInstance) {
  return `${instance.versionId} · ${instance.loader ? `${loaderNames[instance.loader.kind]} ${instance.loader.version}` : 'Vanilla'}`;
}

type PlayActions = {
  loadBedrockBanner?: () => Promise<string>;
  launchBedrock?: () => void;
  selectInstance: (id: string) => void;
  launchInstance: (id: string) => void;
  addVersion: () => void;
  openInstanceSettings: (id: string) => void;
  openInstanceMenu?: (id: string, button: HTMLElement, event: MouseEvent) => void;
};

function setText(element: Element, text: string) {
  if (element.textContent !== text) element.textContent = text;
}

function setArtwork(image: HTMLImageElement, url?: string, fallback?: string) {
  if (image.dataset.artwork === url) return;

  if (url) {
    image.dataset.artwork = url;
    image.onerror = () => {
      if (!fallback || fallback === url) {
        image.removeAttribute('src');
        return;
      }
      image.onerror = () => image.removeAttribute('src');
      image.src = fallback;
    };
    image.src = url;
  } else {
    delete image.dataset.artwork;
    image.removeAttribute('src');
  }
}

export function mountPlayScreen(root: HTMLElement, actions: PlayActions) {
  const title = root.querySelector('#instance-title')!;
  const detail = root.querySelector('#instance-detail')!;
  const badge = root.querySelector<HTMLElement>('#selection-badge')!;
  const heroArt = root.querySelector<HTMLImageElement>('#hero-art')!;
  const launch = root.querySelector<HTMLButtonElement>('#launch-button')!;
  const edit = root.querySelector<HTMLButtonElement>('#open-instance-settings');
  const count = root.querySelector('#library-count')!;
  const emptyLibrary = root.querySelector<HTMLElement>('#empty-library')!;
  const list = root.querySelector('#instance-list')!;
  const template = root.querySelector<HTMLTemplateElement>('#instance-card')!;
  const { openInstanceMenu } = actions;

  let state: PlayState = { instances: [], selectedInstance: null };
  let selected: PlayInstance | undefined;
  let vanillaArtwork = new Map<string, VanillaArtwork>();
  const vanillaBanners = new Map<string, string | undefined>();
  let bedrockArtwork: Promise<{ banner?: string } | undefined> | undefined;
  let artworkRequested = false;

  root.querySelector('#add-version')!.addEventListener('click', actions.addVersion);
  launch.addEventListener('click', () => {
    if (state.bedrock) actions.launchBedrock?.();
    else if (selected) actions.launchInstance(selected.id);
  });
  edit?.addEventListener('click', () => {
    if (selected) actions.openInstanceSettings(selected.id);
  });
  if (openInstanceMenu) {
    const hero = heroArt.closest<HTMLElement>('.hero')!;
    hero.oncontextmenu = (event) => {
      if (!selected || (event.target instanceof Element && event.target.closest('button'))) return;
      event.preventDefault();
      const card = list.querySelector<HTMLButtonElement>(`button[data-instance-id="${selected.id}"]`);
      openInstanceMenu(selected.id, card ?? launch, event);
    };
  }
  heroArt.addEventListener('load', () => {
    heroArt.style.setProperty('--artwork-width', `${heroArt.naturalWidth}px`);
    heroArt.style.setProperty('--artwork-height', `${heroArt.naturalHeight}px`);
  });

  function renderBanner() {
    if (state.bedrock) {
      heroArt.setAttribute('data-official', '');
      if (!bedrockArtwork) {
        setArtwork(heroArt);
        bedrockArtwork = actions.loadBedrockBanner?.()
          .then(banner => ({ banner }))
          .catch(loadBedrockArtwork) ?? loadBedrockArtwork();
      }
      void bedrockArtwork.then(art => {
        if (state.bedrock) setArtwork(heroArt, art?.banner);
      });
      return;
    }
    const versionId = selected?.versionId;
    const custom = selected?.bannerUrl || undefined;
    heroArt.toggleAttribute('data-official', !custom);
    if (custom || !versionId) {
      setArtwork(heroArt, custom);
      return;
    }

    const artwork = vanillaArtwork.get(versionId);
    if (artwork?.contentPath && !vanillaBanners.has(versionId)) {
      vanillaBanners.set(versionId, undefined);
      void loadVanillaBanner(artwork.contentPath, artwork.thumbnail).then((url) => {
        vanillaBanners.set(versionId, url);
        if (selected?.versionId === versionId) renderBanner();
      });
    }
    setArtwork(heroArt, vanillaBanners.get(versionId) ?? artwork?.thumbnail, artwork?.thumbnail);
  }

  function createCard(id: string) {
    const row = template.content.firstElementChild!.cloneNode(true) as HTMLLIElement;
    const button = row.querySelector('button')!;
    button.dataset.instanceId = id;
    button.onclick = () => actions.selectInstance(id);
    if (openInstanceMenu) {
      button.oncontextmenu = (event) => {
        event.preventDefault();
        openInstanceMenu(id, button, event);
      };
    }
    return button;
  }

  function render() {
    const empty = state.instances.length === 0;
    selected = state.bedrock ? undefined : state.instances.find(({ id }) => id === state.selectedInstance);
    const name = selected?.name ?? (empty ? 'Библиотека пуста' : 'Выберите сборку');
    const subtitle = selected ? `Java Edition · ${versionLabel(selected)}` : 'Minecraft Java Edition';

    setText(title, state.bedrock ? "Minecraft" : name);
    setText(detail, state.bedrock ? (state.preview ? 'Preview · Minecraft for Windows' : 'Bedrock Edition · Minecraft for Windows') : subtitle);
    badge.hidden = !selected;
    launch.disabled = (!state.bedrock && !selected) || !!state.launchBusy;
    if (edit) edit.hidden = !selected;
    setText(count, String(state.instances.length));
    emptyLibrary.hidden = !empty;
    renderBanner();

    // Keep buttons attached: artwork and disk replies can arrive between pointerdown and click.
    const cards = new Map(Array.from(list.querySelectorAll('button'), button => [button.dataset.instanceId, button]));
    for (const [index, instance] of state.instances.entries()) {
      const button = cards.get(instance.id) ?? createCard(instance.id);
      button.setAttribute('aria-pressed', String(instance.id === selected?.id));
      button.toggleAttribute('data-pinned', !!instance.pinned);
      setText(button.querySelector('.card-title')!, instance.name);
      setText(button.querySelector('.card-detail')!, versionLabel(instance));
      setArtwork(button.querySelector('img')!, instance.thumbnailUrl || vanillaArtwork.get(instance.versionId)?.thumbnail);
      const row = button.parentElement!;
      const current = list.children.item(index);
      if (row !== current) list.insertBefore(row, current);
    }
    while (list.childElementCount > state.instances.length) list.lastElementChild!.remove();
  }

  return (nextState: PlayState) => {
    state = nextState;
    render();

    if (!artworkRequested && state.instances.some(({ bannerUrl, thumbnailUrl }) => !bannerUrl || !thumbnailUrl)) {
      artworkRequested = true;
      void loadVanillaArtwork().then((artwork) => {
        vanillaArtwork = artwork;
        render();
      });
    }
  };
}
