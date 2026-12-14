export function mountTabs(root: HTMLElement, onChange?: (panelId: string) => void) {
  const tabs = Array.from(root.querySelectorAll<HTMLButtonElement>('[role=tab]'), (button) => ({
    button,
    panel: document.getElementById(button.getAttribute('aria-controls')!)!,
  }));
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

  function showTab(panelId: string) {
    const nextIndex = tabs.findIndex(({ panel }) => panel.id === panelId);
    const selected = tabs[nextIndex];
    if (!selected || !selected.panel.hidden) return;
    const prevIndex = tabs.findIndex(({ panel }) => !panel.hidden);

    for (const tab of tabs) {
      const active = tab === selected;
      tab.button.setAttribute('aria-selected', String(active));
      tab.button.tabIndex = active ? 0 : -1;
      tab.panel.hidden = !active;
      tab.panel.classList.remove('tab-swipe-left', 'tab-swipe-right');
    }

    const launcher = root.closest<HTMLElement>('.launcher');
    const swipeEnabled = !root.closest('[role=tabpanel]')
      && !reducedMotion.matches
      && launcher?.dataset.tabSwipe !== 'off'
      && prevIndex !== -1
      && prevIndex !== nextIndex;
    if (swipeEnabled) {
      const swipeClass = nextIndex > prevIndex ? 'tab-swipe-right' : 'tab-swipe-left';
      void selected.panel.offsetWidth;
      selected.panel.classList.add(swipeClass);
      selected.panel.addEventListener('animationend', () => {
        selected.panel.classList.remove(swipeClass);
      }, { once: true });
    }

    if (!root.closest('[role=tabpanel]')) document.title = `${selected.button.getAttribute('aria-label')} — GMFN Launcher`;
    onChange?.(panelId);
  }

  tabs.forEach(({ button, panel }, index) => {
    button.onclick = () => showTab(panel.id);
    button.onkeydown = (event) => {
      let next: number;
      switch (event.key) {
        case 'ArrowLeft': next = (index + tabs.length - 1) % tabs.length; break;
        case 'ArrowRight': next = (index + 1) % tabs.length; break;
        case 'Home': next = 0; break;
        case 'End': next = tabs.length - 1; break;
        default: return;
      }
      event.preventDefault();
      showTab(tabs[next].panel.id);
      tabs[next].button.focus();
    };
  });

  return showTab;
}
