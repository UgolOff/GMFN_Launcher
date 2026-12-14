type GearSpec = {
  cx: number;
  cy: number;
  teeth: number;
  outer: number;
  root: number;
  hole: number;
};

const SVG_NS = 'http://www.w3.org/2000/svg';

// Symmetric involute-like trapezoidal gear profile (~47% tooth / ~53% gap at pitch circle)
// so meshed flanks visibly drive each other with a crisp mechanical clearance.
function buildGearPath({ cx, cy, teeth, outer, root, hole }: GearSpec): string {
  const step = (Math.PI * 2) / teeth;
  const pts: [number, number][] = [];
  for (let i = 0; i < teeth; i++) {
    const a0 = i * step;
    const a1 = a0 + step * 0.155;
    const a2 = a0 + step * 0.245;
    const a3 = a0 + step * 0.615;
    const a4 = a0 + step * 0.705;
    pts.push([cx + Math.cos(a0) * root, cy + Math.sin(a0) * root]);
    pts.push([cx + Math.cos(a1) * root, cy + Math.sin(a1) * root]);
    pts.push([cx + Math.cos(a2) * outer, cy + Math.sin(a2) * outer]);
    pts.push([cx + Math.cos(a3) * outer, cy + Math.sin(a3) * outer]);
    pts.push([cx + Math.cos(a4) * root, cy + Math.sin(a4) * root]);
  }
  const outerPath = pts
    .map(([x, y], index) => `${index === 0 ? 'M' : 'L'}${x.toFixed(2)} ${y.toFixed(2)}`)
    .join(' ') + ' Z';
  const innerPath =
    `M${(cx + hole).toFixed(2)} ${cy.toFixed(2)} ` +
    `A${hole} ${hole} 0 1 0 ${(cx - hole).toFixed(2)} ${cy.toFixed(2)} ` +
    `A${hole} ${hole} 0 1 0 ${(cx + hole).toFixed(2)} ${cy.toFixed(2)} Z`;
  return `${outerPath} ${innerPath}`;
}

function appendGear(container: Element, spec: GearSpec) {
  const path = document.createElementNS(SVG_NS, 'path');
  path.setAttribute('fill', 'currentColor');
  path.setAttribute('fill-rule', 'evenodd');
  path.setAttribute('d', buildGearPath(spec));
  container.append(path);
}

function meshedAngle(angleA: number, teethA: number, teethB: number, thetaDeg: number): number {
  const stepA = 360 / teethA;
  const stepB = 360 / teethB;
  const refA = thetaDeg - 0.43 * stepA;
  const refB = thetaDeg + 180 - 0.93 * stepB;
  return refB - (angleA - refA) * (teethA / teethB);
}

const MOTES = [
  { x: '16%', size: '4px', dur: '7.4s', delay: '-1.2s', drift: '14px', op: '.46' },
  { x: '29%', size: '3px', dur: '8.6s', delay: '-4.1s', drift: '-12px', op: '.35' },
  { x: '44%', size: '5px', dur: '6.8s', delay: '-2.6s', drift: '20px', op: '.42' },
  { x: '58%', size: '3px', dur: '9.2s', delay: '-5.8s', drift: '-16px', op: '.38' },
  { x: '68%', size: '4px', dur: '7.1s', delay: '-0.8s', drift: '16px', op: '.52' },
  { x: '79%', size: '5px', dur: '6.3s', delay: '-3.4s', drift: '-10px', op: '.48' },
  { x: '89%', size: '3px', dur: '8.0s', delay: '-6.2s', drift: '12px', op: '.40' },
  { x: '37%', size: '4px', dur: '7.9s', delay: '-5.0s', drift: '8px', op: '.32' },
] as const;

export function mountSettingsBanner(banner: HTMLElement, panel: HTMLElement) {
  const titleEl = banner.querySelector<HTMLElement>('#demo-settings-title')!;
  const mainWrap = banner.querySelector<HTMLElement>('.sb-gear-main-wrap')!;
  const satWrap = banner.querySelector<HTMLElement>('.sb-gear-sat-wrap')!;
  const mainGear = banner.querySelector<SVGSVGElement>('.sb-gear-main')!;
  const satGear = banner.querySelector<SVGSVGElement>('.sb-gear-sat')!;
  const rightGearLg = banner.querySelector<SVGGElement>('.sb-right-lg')!;
  const rightGearMd = banner.querySelector<SVGGElement>('.sb-right-md')!;
  const pulseEl = banner.querySelector<HTMLElement>('.sb-gear-pulse')!;
  const particlesEl = banner.querySelector<HTMLElement>('.sb-particles')!;

  // Left meshed pair: identical module (m = 10.375), 8-tooth main + 5-tooth satellite at -54 deg.
  const thetaLeft = -54;
  const mainSpec: GearSpec = { cx: 52, cy: 52, teeth: 8, outer: 47.5, root: 34.7, hole: 22 };
  const satSpec: GearSpec = { cx: 33.28, cy: 33.28, teeth: 5, outer: 31.9, root: 19.1, hole: 10.8 };

  // Right meshed pair: identical module (m = 12.4), 14-tooth large + 9-tooth medium at -142 deg.
  const thetaRight = -142;
  const lgPitch = 86.8;
  const mdPitch = 55.8;
  const lg: GearSpec = { cx: 308, cy: 194, teeth: 14, outer: 94.0, root: 78.6, hole: 39 };
  const rad = (thetaRight * Math.PI) / 180;
  const md: GearSpec = {
    cx: lg.cx + Math.cos(rad) * (lgPitch + mdPitch),
    cy: lg.cy + Math.sin(rad) * (lgPitch + mdPitch),
    teeth: 9,
    outer: 63.0,
    root: 47.6,
    hole: 24,
  };

  mainGear.replaceChildren();
  appendGear(mainGear, mainSpec);
  appendGear(satGear, satSpec);
  appendGear(rightGearLg, lg);
  appendGear(rightGearMd, md);

  const titleText = titleEl.textContent ?? '';
  titleEl.setAttribute('aria-label', titleText);
  titleEl.textContent = '';
  [...titleText].forEach((ch, index) => {
    const span = document.createElement('span');
    span.className = 'sb-char';
    span.setAttribute('aria-hidden', 'true');
    span.style.setProperty('--i', String(index));
    span.textContent = ch === ' ' ? '\u00A0' : ch;
    titleEl.append(span);
  });

  for (const mote of MOTES) {
    const el = document.createElement('span');
    el.className = 'sb-mote';
    el.style.setProperty('--x', mote.x);
    el.style.setProperty('--size', mote.size);
    el.style.setProperty('--dur', mote.dur);
    el.style.setProperty('--delay', mote.delay);
    el.style.setProperty('--drift', mote.drift);
    el.style.setProperty('--op', mote.op);
    particlesEl.append(el);
  }

  const mediaReduce = window.matchMedia('(prefers-reduced-motion: reduce)');
  let reducedMotion = mediaReduce.matches;
  let mainAngle = -28;
  let rightAngle = 14;
  let entranceSpin = 0;
  let lastTime = 0;
  let frameId: number | undefined;
  let pulseTimer: number | undefined;

  function applyAngles(mainDeg: number, lgDeg: number) {
    const satDeg = meshedAngle(mainDeg, mainSpec.teeth, satSpec.teeth, thetaLeft);
    const mdDeg = meshedAngle(lgDeg, lg.teeth, md.teeth, thetaRight);
    mainGear.style.transform = `rotate(${mainDeg.toFixed(2)}deg)`;
    satGear.style.transform = `rotate(${satDeg.toFixed(2)}deg)`;
    rightGearLg.setAttribute('transform', `rotate(${lgDeg.toFixed(2)} ${lg.cx} ${lg.cy})`);
    rightGearMd.setAttribute('transform', `rotate(${mdDeg.toFixed(2)} ${md.cx.toFixed(2)} ${md.cy.toFixed(2)})`);
  }

  function triggerPulse() {
    if (reducedMotion || panel.hidden) return;
    pulseEl.classList.remove('is-pulsing');
    void pulseEl.offsetWidth;
    pulseEl.classList.add('is-pulsing');
  }

  function replayEntrance() {
    window.clearTimeout(pulseTimer);
    if (reducedMotion) {
      applyAngles(-28, 12);
      return;
    }
    banner.classList.remove('is-entering');
    mainWrap.classList.remove('is-entering');
    satWrap.classList.remove('is-entering');
    void banner.offsetWidth;
    banner.classList.add('is-entering');
    mainWrap.classList.add('is-entering');
    satWrap.classList.add('is-entering');
    entranceSpin = 420;
    pulseTimer = window.setTimeout(triggerPulse, 560);
  }

  function tick(now: number) {
    frameId = undefined;
    if (panel.hidden || document.hidden || reducedMotion) return;
    const dt = Math.min((now - lastTime) / 1000, 0.05);
    lastTime = now;

    entranceSpin *= Math.pow(0.05, dt);
    if (entranceSpin < 0.15) entranceSpin = 0;

    mainAngle = (mainAngle + (12 + entranceSpin) * dt) % 36000;
    rightAngle = (rightAngle - 7 * dt) % 36000;
    applyAngles(mainAngle, rightAngle);

    frameId = requestAnimationFrame(tick);
  }

  function stopLoop() {
    if (frameId !== undefined) {
      cancelAnimationFrame(frameId);
      frameId = undefined;
    }
    window.clearTimeout(pulseTimer);
  }

  function syncRunning(entered: boolean) {
    if (panel.hidden || document.hidden) {
      stopLoop();
      return;
    }
    if (reducedMotion) {
      stopLoop();
      applyAngles(-28, 12);
      return;
    }
    if (entered) replayEntrance();
    if (frameId === undefined) {
      lastTime = performance.now();
      frameId = requestAnimationFrame(tick);
    }
  }

  let wasHidden = panel.hidden;
  const observer = new MutationObserver(() => {
    const nowHidden = panel.hidden;
    if (nowHidden !== wasHidden) {
      wasHidden = nowHidden;
      syncRunning(!nowHidden);
    }
  });
  observer.observe(panel, { attributes: true, attributeFilter: ['hidden'] });
  document.addEventListener('visibilitychange', () => syncRunning(false));
  mediaReduce.addEventListener('change', (event) => {
    reducedMotion = event.matches;
    syncRunning(false);
  });

  applyAngles(mainAngle, rightAngle);
  syncRunning(!panel.hidden);
}
