import { SkinViewer } from 'skinview3d';

export type SkinModel = 'classic' | 'slim';
export type DemoSkin = { name: string; model: SkinModel; image: HTMLImageElement };

export async function loadSkin(name: string, model: SkinModel, url: URL): Promise<DemoSkin> {
  const image = new Image();
  image.src = url.href;
  await image.decode();
  return { name, model, image };
}

function drawFace(ctx: CanvasRenderingContext2D, image: HTMLImageElement, x: number, y: number, width: number, height: number,
  base: [number, number], overlay: [number, number], mirror = false) {
  ctx.save();
  if (mirror) {
    ctx.translate(2 * x + width, 0);
    ctx.scale(-1, 1);
  }
  ctx.drawImage(image, ...base, width, height, x, y, width, height);
  ctx.drawImage(image, ...overlay, width, height, x, y, width, height);
  ctx.restore();
}

export function drawHead(canvas: HTMLCanvasElement, skin: DemoSkin) {
  const ctx = canvas.getContext('2d')!;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  drawFace(ctx, skin.image, 0, 0, 8, 8, [8, 8], [40, 8]);
}

// shortcut: without WebGL the demo only draws the front faces of the skin.
export function drawFlatSkin(canvas: HTMLCanvasElement, { image, model }: Pick<DemoSkin, 'image' | 'model'>, angle = 0, bust = false) {
  const ctx = canvas.getContext('2d')!;
  const arm = model === 'slim' ? 3 : 4;
  const legacy = image.naturalHeight === 32;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.save();
  ctx.translate((canvas.width - 28) / 2, bust ? 3 : 0);
  drawFace(ctx, image, 10, 3, 8, 8, [8, 8], [40, 8]);
  drawFace(ctx, image, 10, 11, 8, 12, [20, 20], [20, 36]);
  drawFace(ctx, image, 10 - arm, 11, arm, 12, [44, 20], [44, 36]);
  drawFace(ctx, image, 10, 23, 4, 12, [4, 20], [4, 36]);
  drawFace(ctx, image, 14, 23, 4, 12, legacy ? [4, 20] : [20, 52], [4, 52], legacy);
  ctx.translate(19, 13);
  ctx.rotate(-angle);
  drawFace(ctx, image, -1, -2, arm, 12, legacy ? [44, 20] : [36, 52], [52, 52], legacy);
  ctx.restore();
}

export function mountSkinPreview(stage: HTMLElement) {
  const canvas = stage.querySelector('canvas')!;
  const flat = stage.querySelector<HTMLCanvasElement>('.demo-flat-skin')!;
  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
  let viewer: SkinViewer | null | undefined;
  let frame = 0;
  let rest: (() => void) | undefined;

  function stop() {
    cancelAnimationFrame(frame);
    rest?.();
    rest = undefined;
  }

  function show(skin: DemoSkin, wave = false) {
    stop();
    if (viewer === undefined) {
      try {
        viewer = new SkinViewer({ canvas, width: canvas.width, height: canvas.height, renderPaused: true,
          enableControls: false, fov: 30 });
        viewer.playerWrapper.rotation.y = 0.34;
        viewer.controls.target.set(0, 11, 0);
        viewer.camera.position.set(0, 14, 36);
        viewer.controls.update();
      } catch {
        viewer = null;
        canvas.hidden = true;
        flat.hidden = false;
      }
    }
    viewer?.loadSkin(skin.image, { model: skin.model === 'slim' ? 'slim' : 'default' });

    function draw(angle: number, lift = 0, sway = 0) {
      if (viewer) {
        const { skin: model } = viewer.playerObject;
        model.leftArm.rotation.set(lift * (-0.33 + 0.12 * sway), 0, angle);
        model.rightArm.rotation.x = 0.13 * lift;
        model.rotation.set(0, -0.12 * lift, lift * (0.09 - 0.035 * sway));
        model.head.rotation.set(lift * (-0.12 + 0.07 * sway), -0.13 * lift, 0.15 * lift);
        viewer.render();
      } else {
        drawFlatSkin(flat, skin, angle, true);
      }
    }

    draw(0);
    if (wave && !reducedMotion.matches) {
      // Shoulder and head motion inspired by Bedrock's The Wave: https://minecraft.wiki/w/File:Emote_Wave.gif
      const duration = 2;
      const raiseTime = 0.36;
      const lowerTime = 0.44;
      let start: number | undefined;
      rest = () => draw(0);
      const animate = (now: number) => {
        start ??= now;
        const time = (now - start) / 1000;
        if (time >= duration) {
          stop();
          return;
        }
        const ramp = Math.min(1, time / raiseTime, (duration - time) / lowerTime);
        const lift = ramp * ramp * (3 - 2 * ramp);
        const sway = Math.cos((time - raiseTime) * (2 * Math.PI / 0.48));
        draw(lift * (2.65 - 0.23 * sway), lift, sway);
        frame = requestAnimationFrame(animate);
      };
      frame = requestAnimationFrame(animate);
    }
  }

  reducedMotion.addEventListener('change', () => { if (reducedMotion.matches) stop(); });
  window.addEventListener('pagehide', event => {
    stop();
    if (!event.persisted) viewer?.dispose();
  });
  return { show, stop };
}
