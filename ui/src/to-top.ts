const SHOW_AFTER = 320;

export function mountToTop(root: HTMLElement) {
  const panel = root.querySelector<HTMLElement>('#settings-panel');
  const button = root.querySelector<HTMLButtonElement>('#settings-to-top');
  if (!panel || !button) return;
  const sync = () => { button.hidden = panel.hidden || panel.scrollTop < SHOW_AFTER; };
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  panel.addEventListener('scroll', sync, { passive: true });
  new MutationObserver(sync).observe(panel, { attributeFilter: ['hidden'] });
  button.onclick = () => panel.scrollTo({ top: 0, behavior: reduced.matches ? 'auto' : 'smooth' });
  sync();
}
