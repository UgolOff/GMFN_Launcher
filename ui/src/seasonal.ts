import './seasonal.css';

export type ThemeMode = 'standard' | 'seasonal';
export type SeasonKind = 'winter' | 'spring' | 'summer' | 'autumn';
export type SeasonChoice = 'auto' | SeasonKind;

const MODE_KEY = 'gmfn-theme-mode';
const SEASON_KEY = 'gmfn-theme-season';
const PARTICLES_KEY = 'gmfn-theme-particles';
const TAB_SWIPE_KEY = 'gmfn-tab-swipe';

const SEASON_LABELS: Record<SeasonKind, { name: string }> = {
  winter: { name: 'Зима' },
  spring: { name: 'Весна' },
  summer: { name: 'Лето' },
  autumn: { name: 'Осень' },
};

export function detectCurrentSeason(date = new Date()): SeasonKind {
  const month = date.getMonth() + 1;
  if (month === 12 || month <= 2) return 'winter';
  if (month >= 3 && month <= 5) return 'spring';
  if (month >= 6 && month <= 8) return 'summer';
  return 'autumn';
}

function parseMode(value: string | null): ThemeMode {
  return value === 'standard' ? 'standard' : 'seasonal';
}

function parseSeasonChoice(value: string | null): SeasonChoice {
  return value === 'winter' || value === 'spring' || value === 'summer' || value === 'autumn' ? value : 'auto';
}

function parseParticles(value: string | null): boolean {
  return value !== 'off';
}

function parseHtml(html: string): DocumentFragment {
  return document.createRange().createContextualFragment(html);
}

const GARLAND_COLORS = ['#9be2ff', '#ff7b89', '#ffe17d', '#89f0c2'] as const;

function buildWinterGarlandHtml(): string {
  const step = 96;
  const count = 30;
  const width = step * count;
  const wireSegments: string[] = ['M0 1'];
  const sockets: string[] = [];
  const bulbs: string[] = [];

  for (let i = 0; i < count; i += 1) {
    const x0 = i * step;
    const cx = x0 + step / 2;
    const x1 = x0 + step;
    const color = GARLAND_COLORS[i % GARLAND_COLORS.length];
    wireSegments.push(`Q${cx} 17 ${x1} 1`);
    sockets.push(
      `<rect x="${cx - 2.3}" y="8" width="4.6" height="3.6" rx="1.1"/>`,
    );
    bulbs.push(
      `<g class="garland-bulb" color="${color}">`
      + `<ellipse cx="${cx}" cy="15.2" rx="3.4" ry="4.2" fill="${color}"/>`
      + `<circle cx="${cx - 1}" cy="13.7" r="1.05" fill="#ffffff" opacity=".72"/>`
      + `</g>`,
    );
  }

  const wirePath = wireSegments.join(' ');
  return `
  <div class="winter-garland" aria-hidden="true">
    <svg viewBox="0 0 ${width} 28" width="${width}" height="28">
      <path class="garland-wire-base" d="${wirePath}" fill="none"/>
      <path class="garland-wire-highlight" d="${wirePath}" fill="none"/>
      <g class="garland-sockets">${sockets.join('')}</g>
      <g class="garland-bulbs">${bulbs.join('')}</g>
    </svg>
  </div>`;
}

const TOP_BAR_DECOR_HTML = `
  <div class="summer-top-rays" aria-hidden="true"></div>
  <div class="autumn-top-glow" aria-hidden="true"></div>
  <svg class="spring-top-branch" viewBox="0 0 210 56" fill="none" aria-hidden="true">
    <path d="M210 6 C175 14, 148 18, 118 32 C98 41, 78 44, 58 42" stroke="#6b4b59" stroke-width="2.5" stroke-linecap="round"/>
    <path d="M158 18 C144 8, 134 6, 122 8" stroke="#6b4b59" stroke-width="1.8" stroke-linecap="round"/>
    <g fill="#f7b3cc">
      <circle cx="122" cy="8" r="4.5"/><circle cx="127" cy="12" r="4"/><circle cx="117" cy="12" r="3.8"/>
      <circle cx="152" cy="23" r="5"/><circle cx="158" cy="26" r="4.2"/><circle cx="147" cy="28" r="4"/>
      <circle cx="96" cy="39" r="5"/><circle cx="102" cy="42" r="4.2"/><circle cx="91" cy="44" r="3.8"/>
      <circle cx="62" cy="42" r="4.5"/><circle cx="57" cy="38" r="3.6"/>
    </g>
    <g fill="#ffe3ef">
      <circle cx="122" cy="10" r="1.7"/><circle cx="152" cy="26" r="2"/><circle cx="96" cy="42" r="2"/><circle cx="60" cy="41" r="1.6"/>
    </g>
  </svg>
  ${buildWinterGarlandHtml()}
`;

const BRAND_ORNAMENTS_HTML = `
  <svg class="brand-ornament orn-winter" viewBox="0 0 40 34" aria-hidden="true">
    <path d="M7 24 C10 8, 22 4, 33 12 C28 14, 26 19, 27 24 Z" fill="#d93644"/>
    <path d="M12 19 C15 11, 22 8, 30 12" fill="none" stroke="#ff6b78" stroke-width="2" stroke-linecap="round" opacity=".55"/>
    <rect x="4" y="21" width="26" height="7" rx="3.5" fill="#f3f8ff"/>
    <circle cx="34" cy="13" r="4.5" fill="#ffffff"/>
  </svg>
  <svg class="brand-ornament orn-spring" viewBox="0 0 28 28" aria-hidden="true">
    <g fill="#f7a8c6">
      <ellipse cx="14" cy="6.5" rx="3.6" ry="5.5"/>
      <ellipse cx="14" cy="6.5" rx="3.6" ry="5.5" transform="rotate(72 14 14)"/>
      <ellipse cx="14" cy="6.5" rx="3.6" ry="5.5" transform="rotate(144 14 14)"/>
      <ellipse cx="14" cy="6.5" rx="3.6" ry="5.5" transform="rotate(216 14 14)"/>
      <ellipse cx="14" cy="6.5" rx="3.6" ry="5.5" transform="rotate(288 14 14)"/>
    </g>
    <circle cx="14" cy="14" r="3" fill="#ffe785"/>
  </svg>
  <svg class="brand-ornament orn-summer" viewBox="0 0 28 28" aria-hidden="true">
    <g stroke="#ffd166" stroke-width="2.2" stroke-linecap="round">
      <path d="M14 2v4M14 22v4M2 14h4M22 14h4M5.5 5.5l2.8 2.8M19.7 19.7l2.8 2.8M22.5 5.5l-2.8 2.8M8.3 19.7l-2.8 2.8"/>
    </g>
    <circle cx="14" cy="14" r="5.5" fill="#ffe07d"/>
  </svg>
  <svg class="brand-ornament orn-autumn" viewBox="0 0 30 30" aria-hidden="true">
    <path d="M15 3 L18 10 L25 8 L21 14 L27 17 L19 19 L20 24 L15 21 L10 24 L11 19 L3 17 L9 14 L5 8 L12 10 Z" fill="#f0803c"/>
    <path d="M15 21 L15 27" stroke="#9e4720" stroke-width="2" stroke-linecap="round"/>
  </svg>
`;

const HERO_DECOR_HTML = `
  <svg class="hero-season-decor decor-winter" viewBox="0 0 1040 250" preserveAspectRatio="none" aria-hidden="true">
    <path d="M0 0 H1040 V12 C1000 18 985 8 945 14 C905 20 875 9 830 15 C785 21 755 8 710 13 C660 18 630 10 580 15 C530 20 490 8 440 14 C390 20 350 9 300 15 C250 21 200 10 150 15 C100 20 50 9 0 14 Z"
          fill="rgba(232,247,255,.88)"/>
    <path d="M120 13 l5 18 l5 -18 M340 13 l4 14 l4 -14 M620 13 l6 22 l5 -22 M860 13 l5 17 l4 -17 M975 13 l4 13 l4 -13"
          fill="rgba(182,231,255,.55)"/>
  </svg>
  <svg class="hero-season-decor decor-spring" viewBox="0 0 1040 250" preserveAspectRatio="xMaxYMin slice" aria-hidden="true">
    <path d="M1040 14 C970 30 920 48 860 72 C820 88 790 82 760 96" stroke="rgba(122,82,99,.78)" stroke-width="4" fill="none" stroke-linecap="round"/>
    <path d="M940 42 C915 22 895 16 868 18" stroke="rgba(122,82,99,.72)" stroke-width="2.8" fill="none" stroke-linecap="round"/>
    <g fill="#f8b4cf" opacity=".92">
      <circle cx="870" cy="18" r="7"/><circle cx="880" cy="24" r="6"/><circle cx="862" cy="26" r="5.5"/>
      <circle cx="916" cy="54" r="8"/><circle cx="927" cy="60" r="6.5"/><circle cx="906" cy="62" r="6"/>
      <circle cx="826" cy="82" r="7.5"/><circle cx="836" cy="88" r="6"/><circle cx="816" cy="89" r="5.5"/>
      <circle cx="766" cy="94" r="6.5"/><circle cx="758" cy="89" r="5"/>
    </g>
    <g fill="#ffe999">
      <circle cx="870" cy="21" r="2.2"/><circle cx="916" cy="57" r="2.5"/><circle cx="826" cy="85" r="2.3"/>
    </g>
  </svg>
  <svg class="hero-season-decor decor-summer" viewBox="0 0 1040 250" preserveAspectRatio="xMaxYMin slice" aria-hidden="true">
    <defs>
      <radialGradient id="gmfn-summer-sun" cx="50%" cy="50%" r="50%">
        <stop offset="0%" stop-color="#ffe78c" stop-opacity=".75"/>
        <stop offset="45%" stop-color="#ffd166" stop-opacity=".22"/>
        <stop offset="100%" stop-color="#ffd166" stop-opacity="0"/>
      </radialGradient>
    </defs>
    <circle cx="965" cy="46" r="125" fill="url(#gmfn-summer-sun)"/>
    <circle cx="965" cy="46" r="22" fill="#ffe999" opacity=".88"/>
    <path d="M965 46 L760 250 M965 46 L860 250 M965 46 L670 190" stroke="rgba(255,232,145,.13)" stroke-width="26"/>
  </svg>
  <svg class="hero-season-decor decor-autumn" viewBox="0 0 1040 250" preserveAspectRatio="xMaxYMin slice" aria-hidden="true">
    <path d="M1040 8 C985 26 942 46 894 64" stroke="rgba(128,74,44,.75)" stroke-width="3.5" fill="none" stroke-linecap="round"/>
    <g transform="translate(955 18) rotate(18)" fill="#f4a261" opacity=".9">
      <path d="M15 3 L18 10 L25 8 L21 14 L27 17 L19 19 L20 24 L15 21 L10 24 L11 19 L3 17 L9 14 L5 8 L12 10 Z"/>
    </g>
    <g transform="translate(905 42) rotate(-22) scale(1.15)" fill="#e76f51" opacity=".88">
      <path d="M15 3 L18 10 L25 8 L21 14 L27 17 L19 19 L20 24 L15 21 L10 24 L11 19 L3 17 L9 14 L5 8 L12 10 Z"/>
    </g>
    <g transform="translate(866 56) rotate(10) scale(.9)" fill="#f6c15c" opacity=".85">
      <path d="M15 3 L18 10 L25 8 L21 14 L27 17 L19 19 L20 24 L15 21 L10 24 L11 19 L3 17 L9 14 L5 8 L12 10 Z"/>
    </g>
  </svg>
`;

const LAUNCH_SNOW_CAP_HTML = `
  <svg class="launch-snow-cap" viewBox="0 0 120 12" preserveAspectRatio="none" aria-hidden="true">
    <path d="M2 7 C14 1, 30 2, 42 6 C54 9, 68 1, 86 4 C100 6, 110 2, 118 7 C115 11, 102 9, 90 10 C72 12, 54 11, 36 10 C18 9, 8 11, 2 7 Z" fill="#f3f9ff"/>
  </svg>
`;

type Particle = {
  x: number;
  y: number;
  size: number;
  vx: number;
  vy: number;
  phase: number;
  alpha: number;
  rot: number;
  vrot: number;
  color: string;
};

function mountDecorations(root: HTMLElement) {
  const topBar = root.querySelector<HTMLElement>('.top-bar');
  const brand = root.querySelector<HTMLElement>('.brand');

  if (topBar && !topBar.querySelector('.winter-garland')) {
    topBar.append(parseHtml(TOP_BAR_DECOR_HTML));
  }
  if (brand && !brand.closest('.brand-wrap')) {
    const wrap = document.createElement('span');
    wrap.className = 'brand-wrap';
    brand.before(wrap);
    wrap.append(parseHtml(BRAND_ORNAMENTS_HTML), brand);
  }

  const playHero = root.querySelector<HTMLElement>('#play-panel .hero');
  if (playHero && !playHero.querySelector('.hero-season-decor')) {
    playHero.prepend(parseHtml(HERO_DECOR_HTML));
  }

  const launchButton = root.querySelector<HTMLElement>('#launch-button');
  if (launchButton && !launchButton.querySelector('.launch-snow-cap')) {
    launchButton.prepend(parseHtml(LAUNCH_SNOW_CAP_HTML));
  }

  let canvas = root.querySelector<HTMLCanvasElement>('.season-canvas');
  if (!canvas) {
    canvas = document.createElement('canvas');
    canvas.className = 'season-canvas';
    canvas.setAttribute('aria-hidden', 'true');
    root.prepend(canvas);
  }

  return { canvas };
}

function createParticleEngine(root: HTMLElement, canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d');
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  let width = 0;
  let height = 0;
  let active = false;
  let season: SeasonKind = detectCurrentSeason();
  let rafId = 0;
  let particles: Particle[] = [];

  function resize() {
    if (!ctx) return;
    const rect = root.getBoundingClientRect();
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    width = rect.width;
    height = rect.height;
    canvas.width = Math.max(1, Math.round(width * dpr));
    canvas.height = Math.max(1, Math.round(height * dpr));
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  }

  function spawn(randomY: boolean): Particle {
    const x = Math.random() * Math.max(width, 320);
    const y = randomY
      ? Math.random() * Math.max(height, 240)
      : (season === 'summer' ? height + 12 : -14);

    if (season === 'winter') {
      return {
        x, y,
        size: 1.6 + Math.random() * 3.1,
        vy: 0.45 + Math.random() * 1.1,
        vx: -0.25 + Math.random() * 0.5,
        phase: Math.random() * Math.PI * 2,
        alpha: 0.35 + Math.random() * 0.55,
        rot: 0, vrot: 0,
        color: '#eaf7ff',
      };
    }
    if (season === 'spring') {
      const palette = ['#f7b2cd', '#ffd1e3', '#f497bc', '#ffe8f2'];
      return {
        x, y,
        size: 4 + Math.random() * 4.2,
        vy: 0.52 + Math.random() * 0.8,
        vx: -0.45 - Math.random() * 0.45,
        phase: Math.random() * Math.PI * 2,
        alpha: 0.42 + Math.random() * 0.45,
        rot: Math.random() * Math.PI * 2,
        vrot: (Math.random() - 0.5) * 0.04,
        color: palette[(Math.random() * palette.length) | 0],
      };
    }
    if (season === 'summer') {
      return {
        x, y,
        size: 2 + Math.random() * 2.6,
        vy: -(0.18 + Math.random() * 0.4),
        vx: (Math.random() - 0.5) * 0.34,
        phase: Math.random() * Math.PI * 2,
        alpha: 0.35 + Math.random() * 0.55,
        rot: 0, vrot: 0,
        color: Math.random() > 0.25 ? '#ffe37d' : '#7ef2e6',
      };
    }
    const palette = ['#f4a261', '#e76f51', '#f6c15c', '#d95d39', '#c84b31'];
    return {
      x, y,
      size: 5.2 + Math.random() * 4.8,
      vy: 0.62 + Math.random() * 0.9,
      vx: -0.35 + Math.random() * 0.78,
      phase: Math.random() * Math.PI * 2,
      alpha: 0.5 + Math.random() * 0.4,
      rot: Math.random() * Math.PI * 2,
      vrot: (Math.random() - 0.5) * 0.045,
      color: palette[(Math.random() * palette.length) | 0],
    };
  }

  function resetParticles() {
    const counts: Record<SeasonKind, number> = { winter: 52, spring: 28, summer: 24, autumn: 26 };
    particles = Array.from({ length: counts[season] }, () => spawn(true));
  }

  function stop() {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    if (ctx) ctx.clearRect(0, 0, width, height);
  }

  function frame(now: number) {
    if (!active || document.hidden || reducedMotion.matches || !ctx) {
      stop();
      return;
    }
    rafId = requestAnimationFrame(frame);
    ctx.clearRect(0, 0, width, height);

    for (let i = 0; i < particles.length; i++) {
      const p = particles[i];
      p.phase += 0.02;
      p.x += p.vx + Math.sin(p.phase) * (season === 'summer' ? 0.3 : 0.44);
      p.y += p.vy;

      if (season === 'summer' ? p.y < -16 : p.y > height + 18) {
        particles[i] = spawn(false);
        continue;
      }
      if (p.x < -20) p.x = width + 18;
      if (p.x > width + 20) p.x = -18;

      ctx.save();
      ctx.translate(p.x, p.y);

      if (season === 'winter') {
        ctx.globalAlpha = p.alpha;
        ctx.fillStyle = p.color;
        if (p.size > 3.3) {
          ctx.fillRect(-p.size / 2, -1, p.size, 2);
          ctx.fillRect(-1, -p.size / 2, 2, p.size);
        } else {
          ctx.beginPath();
          ctx.arc(0, 0, p.size * 0.55, 0, Math.PI * 2);
          ctx.fill();
        }
      } else if (season === 'spring') {
        p.rot += p.vrot;
        ctx.rotate(p.rot);
        ctx.globalAlpha = p.alpha;
        ctx.fillStyle = p.color;
        ctx.beginPath();
        ctx.ellipse(0, 0, p.size, p.size * 0.56, 0, 0, Math.PI * 2);
        ctx.fill();
      } else if (season === 'summer') {
        const pulse = 0.45 + 0.55 * Math.sin(now * 0.003 + p.phase * 2);
        ctx.globalAlpha = p.alpha * pulse;
        ctx.shadowBlur = 10;
        ctx.shadowColor = p.color;
        ctx.fillStyle = p.color;
        ctx.fillRect(-p.size / 2, -p.size / 2, p.size, p.size);
      } else {
        p.rot += p.vrot;
        ctx.rotate(p.rot);
        ctx.globalAlpha = p.alpha;
        ctx.fillStyle = p.color;
        ctx.beginPath();
        ctx.moveTo(0, -p.size);
        ctx.quadraticCurveTo(p.size * 0.75, -p.size * 0.15, 0, p.size);
        ctx.quadraticCurveTo(-p.size * 0.75, -p.size * 0.15, 0, -p.size);
        ctx.fill();
      }

      ctx.restore();
    }
  }

  function start() {
    if (!active || document.hidden || reducedMotion.matches || !ctx || rafId) return;
    resize();
    if (!particles.length) resetParticles();
    rafId = requestAnimationFrame(frame);
  }

  new ResizeObserver(resize).observe(root);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) stop();
    else start();
  });
  reducedMotion.addEventListener('change', () => {
    if (reducedMotion.matches) stop();
    else start();
  });

  return {
    update(enabled: boolean, nextSeason: SeasonKind) {
      const seasonChanged = season !== nextSeason;
      season = nextSeason;
      active = enabled;
      if (!active) {
        stop();
        return;
      }
      resize();
      if (seasonChanged || !particles.length) resetParticles();
      start();
    },
  };
}

export function mountSeasonal(root: HTMLElement) {
  const modeRadios = Array.from(root.querySelectorAll<HTMLInputElement>('input[name="theme-mode"]'));
  const subpanel = root.querySelector<HTMLElement>('#seasonal-subpanel');
  const seasonButtons = Array.from(root.querySelectorAll<HTMLButtonElement>('[data-season-pick]'));
  const particlesSwitch = root.querySelector<HTMLInputElement>('#seasonal-particles');
  const tabSwipeSwitch = root.querySelector<HTMLInputElement>('#tab-swipe-animation');
  const activeCaption = root.querySelector<HTMLElement>('#season-active-caption');
  const autoDesc = root.querySelector<HTMLElement>('#season-auto-desc');
  const colorsNote = root.querySelector<HTMLElement>('#colors-seasonal-note');
  const card = root.querySelector<HTMLElement>('.appearance-mode-card');

  const { canvas } = mountDecorations(root);
  const engine = createParticleEngine(root, canvas);

  let mode: ThemeMode = 'seasonal';
  let seasonChoice: SeasonChoice = 'auto';
  let particles = true;
  let tabSwipe = true;

  try {
    mode = parseMode(localStorage.getItem(MODE_KEY));
    seasonChoice = parseSeasonChoice(localStorage.getItem(SEASON_KEY));
    particles = parseParticles(localStorage.getItem(PARTICLES_KEY));
    tabSwipe = parseParticles(localStorage.getItem(TAB_SWIPE_KEY));
  } catch (error) {
    console.warn('Не удалось загрузить настройку сезонного вида', error);
  }

  let savedMode = mode;
  let savedSeasonChoice = seasonChoice;
  let savedParticles = particles;
  let savedTabSwipe = tabSwipe;

  function apply() {
    const detected = detectCurrentSeason();
    const resolvedSeason: SeasonKind = seasonChoice === 'auto' ? detected : seasonChoice;
    const info = SEASON_LABELS[resolvedSeason];

    root.dataset.themeMode = mode;
    root.dataset.season = resolvedSeason;
    root.dataset.particles = particles ? 'on' : 'off';
    root.dataset.tabSwipe = tabSwipe ? 'on' : 'off';

    if (autoDesc) autoDesc.textContent = `Сейчас: ${SEASON_LABELS[detected].name}`;
    if (activeCaption) {
      activeCaption.textContent = seasonChoice === 'auto'
        ? `Авто по дате (${info.name})`
        : `Выбрано вручную: ${info.name}`;
    }
    if (colorsNote) {
      colorsNote.textContent = `В сезонном виде активна палитра «${info.name}». Ваши цвета сохранятся для стандартного вида.`;
    }

    for (const radio of modeRadios) radio.checked = radio.value === mode;
    if (subpanel) subpanel.hidden = mode !== 'seasonal';
    for (const button of seasonButtons) {
      button.setAttribute('aria-pressed', String(button.dataset.seasonPick === seasonChoice));
    }
    if (particlesSwitch) particlesSwitch.checked = particles;
    if (tabSwipeSwitch) tabSwipeSwitch.checked = tabSwipe;

    engine.update(mode === 'seasonal' && particles, resolvedSeason);
  }

  function notifyForm() {
    card?.dispatchEvent(new Event('change', { bubbles: true }));
  }

  for (const radio of modeRadios) {
    radio.addEventListener('change', () => {
      if (!radio.checked) return;
      mode = parseMode(radio.value);
      apply();
    });
  }

  for (const button of seasonButtons) {
    button.addEventListener('click', () => {
      seasonChoice = parseSeasonChoice(button.dataset.seasonPick ?? null);
      mode = 'seasonal';
      apply();
      notifyForm();
    });
  }

  particlesSwitch?.addEventListener('change', () => {
    particles = particlesSwitch.checked;
    apply();
  });

  tabSwipeSwitch?.addEventListener('change', () => {
    tabSwipe = tabSwipeSwitch.checked;
    apply();
  });

  apply();

  return {
    dirty: () => mode !== savedMode || seasonChoice !== savedSeasonChoice || particles !== savedParticles || tabSwipe !== savedTabSwipe,
    reset() {
      mode = savedMode;
      seasonChoice = savedSeasonChoice;
      particles = savedParticles;
      tabSwipe = savedTabSwipe;
      apply();
    },
    save() {
      localStorage.setItem(MODE_KEY, mode);
      localStorage.setItem(SEASON_KEY, seasonChoice);
      localStorage.setItem(PARTICLES_KEY, particles ? 'on' : 'off');
      localStorage.setItem(TAB_SWIPE_KEY, tabSwipe ? 'on' : 'off');
      savedMode = mode;
      savedSeasonChoice = seasonChoice;
      savedParticles = particles;
      savedTabSwipe = tabSwipe;
    },
  };
}
