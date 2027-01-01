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

export function mountSettingsBanner(banner: HTMLElement) {
  const mainGear = banner.querySelector<SVGSVGElement>('.sb-gear-main')!;
  const satGear = banner.querySelector<SVGSVGElement>('.sb-gear-sat')!;
  const rightGearLg = banner.querySelector<SVGGElement>('.sb-right-lg')!;
  const rightGearMd = banner.querySelector<SVGGElement>('.sb-right-md')!;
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

  const mainAngle = -28;
  const rightAngle = 14;
  const satAngle = meshedAngle(mainAngle, mainSpec.teeth, satSpec.teeth, thetaLeft);
  const mdAngle = meshedAngle(rightAngle, lg.teeth, md.teeth, thetaRight);
  function spin(gear: SVGElement, spec: GearSpec, angle: number, reverse = false) {
    gear.style.transformOrigin = gear instanceof SVGSVGElement ? 'center' : `${spec.cx}px ${spec.cy}px`;
    gear.style.transform = `rotate(${angle}deg)`;
    gear.style.animationDuration = `${spec.teeth * 2}s`;
    gear.style.animationDirection = reverse ? 'reverse' : 'normal';
  }
  spin(mainGear, mainSpec, mainAngle);
  spin(satGear, satSpec, satAngle, true);
  spin(rightGearLg, lg, rightAngle, true);
  spin(rightGearMd, md, mdAngle);
}
