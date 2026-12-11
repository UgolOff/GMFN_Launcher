export function mountTabs(root: HTMLElement, onChange?: (panelId: string) => void) {
  const tabs = Array.from(root.querySelectorAll<HTMLButtonElement>('[role=tab]'), (button) => ({
    button,
    panel: document.getElementById(button.getAttribute('aria-controls')!)!,
  }));

  function showTab(panelId: string) {
    const selected = tabs.find(({ panel }) => panel.id === panelId)!;
    if (!selected.panel.hidden) return;

    for (const tab of tabs) {
      const active = tab === selected;
      tab.button.setAttribute('aria-selected', String(active));
      tab.button.tabIndex = active ? 0 : -1;
      tab.panel.hidden = !active;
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
