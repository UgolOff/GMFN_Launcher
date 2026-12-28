import { loaderNames, versionLabel, type PlayInstance } from '../play-screen';

export function connectGeneral(frame: HTMLIFrameElement, instance: PlayInstance, { getMemory, setMemory, getModUpdateCheck, setModUpdateCheck }: {
  getMemory(): number | null;
  setMemory(limit: number | null): Promise<void>;
  getModUpdateCheck(): boolean;
  setModUpdateCheck(enabled: boolean): Promise<void>;
}) {
  const doc = frame.contentDocument!;
  const input = doc.querySelector<HTMLInputElement>('#memory-value')!, slider = doc.querySelector<HTMLInputElement>('#memory-slider')!;
  const inherit = doc.querySelector<HTMLInputElement>('#use-default-memory')!;
  const scale = doc.querySelector<HTMLElement>('#memory-scale')!, ticks = doc.getElementById('memory-ticks')!;
  const message = doc.createElement('p'); message.setAttribute('role', 'status'); scale.after(message);
  const updateCheck = doc.querySelector<HTMLInputElement>('#check-mod-updates')!;
  const updateMessage = doc.getElementById('mod-update-setting-status')!;
  updateCheck.checked = getModUpdateCheck();
  updateCheck.onchange = async () => {
    updateCheck.disabled = true;
    updateMessage.hidden = true;
    try { await setModUpdateCheck(updateCheck.checked); }
    catch (error) {
      updateMessage.textContent = String(error);
      updateMessage.hidden = false;
    }
    finally {
      updateCheck.checked = getModUpdateCheck();
      updateCheck.disabled = false;
    }
  };
  let custom = getMemory(), saving = false;
  input.min = '1'; input.max = '4294967295';
  doc.getElementById('pack-target')!.textContent = `Minecraft ${versionLabel(instance)}`;
  doc.getElementById('overview-version')!.textContent = instance.versionId;
  doc.getElementById('overview-loader')!.textContent = instance.loader ? `${loaderNames[instance.loader.kind]} ${instance.loader.version}` : 'Vanilla';
  const banner = doc.querySelector<HTMLImageElement>('.overview > img')!;
  function paint() {
    if (!input.validity.valid) return;
    slider.min = String(Math.min(512, input.valueAsNumber));
    slider.max = String(Math.max(16384, Math.ceil(input.valueAsNumber / 256) * 256));
    slider.value = input.value;
    const position = (value: number) => `${100 * (value - Number(slider.min)) / (Number(slider.max) - Number(slider.min))}%`;
    scale.style.setProperty('--memory-fill', position(slider.valueAsNumber));
    slider.setAttribute('aria-valuetext', `${input.value} МиБ`);
    ticks.replaceChildren(...[Number(slider.min), 4096, 8192, 12288, Number(slider.max)].map(n => {
      const label = doc.createElement('span'); label.textContent = String(n); label.style.setProperty('--memory-position', position(n)); return label;
    }));
  }
  function sync() {
    if (!updateCheck.disabled) updateCheck.checked = getModUpdateCheck();
    doc.getElementById('pack-name')!.textContent = doc.getElementById('overview-name')!.textContent = frame.dataset.name!;
    const art = document.querySelector<HTMLImageElement>(`[data-instance-id="${instance.id}"] .card-thumbnail img`)?.src;
    banner.hidden = !art; if (art) banner.src = art; else banner.removeAttribute('src');
    inherit.checked = getMemory() == null;
    input.value = String(getMemory() ?? frame.dataset.defaultMemory);
    inherit.disabled = saving;
    input.disabled = slider.disabled = saving || inherit.checked;
    paint();
  }
  async function commit() {
    if (saving || !inherit.checked && !input.reportValidity()) return;
    const next = inherit.checked ? null : input.valueAsNumber;
    if (next !== null) custom = next;
    saving = true; inherit.disabled = slider.disabled = input.disabled = true;
    try { await setMemory(next); message.textContent = 'Лимит сохранён.'; }
    catch (error) { message.textContent = String(error); }
    finally { saving = false; sync(); }
  }
  slider.oninput = () => { input.value = slider.value; paint(); };
  input.oninput = paint;
  input.onchange = slider.onchange = commit;
  inherit.onchange = () => { if (!inherit.checked) input.value = String(custom ?? frame.dataset.defaultMemory); void commit(); };
  frame.contentWindow!.addEventListener('gmfn-memory-change', sync);
  sync();
}
