import { Channel, invoke } from '@tauri-apps/api/core';
import { applySavedAccent } from './colors';

type Check = { version: string | null; error: string | null };
type Progress = { completed: number; total: number };

const checking = document.querySelector<HTMLElement>('#update-checking')!;
const available = document.querySelector<HTMLElement>('#update-available')!;
const checkingTitle = document.querySelector('#update-checking-title')!;
const checkingDescription = document.querySelector('#update-checking-description')!;
const progressBar = document.querySelector<HTMLElement>('#update-progress')!;
const title = document.querySelector('#update-available-title')!;
const description = document.querySelector('#update-available-description')!;
const later = document.querySelector<HTMLButtonElement>('#update-later')!;
const install = document.querySelector<HTMLButtonElement>('#update-install')!;

function showOffer() {
  checking.hidden = true;
  available.hidden = false;
  later.focus();
}

function showError(error: unknown, canRetry: boolean) {
  title.textContent = 'Не удалось обновить лаунчер';
  description.textContent = String(error);
  install.hidden = !canRetry;
  install.textContent = 'Повторить';
  later.textContent = 'Открыть лаунчер';
  later.classList.toggle('update-button-primary', !canRetry);
  later.disabled = false;
  showOffer();
}

async function openLauncher() {
  later.disabled = true;
  try { await invoke('open_launcher'); }
  catch (error) { showError(error, false); }
}

later.onclick = () => { void openLauncher(); };
install.onclick = async () => {
  checkingTitle.textContent = 'Подготовка обновления…';
  checkingDescription.textContent = 'Сверяем установленные файлы.';
  progressBar.removeAttribute('aria-valuenow');
  progressBar.style.removeProperty('--progress');
  available.hidden = true;
  checking.hidden = false;

  const progress = new Channel<Progress>();
  progress.onmessage = ({ completed, total }) => {
    if (!total || completed === total) {
      checkingTitle.textContent = 'Установка обновления…';
      checkingDescription.textContent = 'Проверяем файлы и готовим перезапуск.';
      if (total) {
        progressBar.setAttribute('aria-valuenow', '100');
        progressBar.style.setProperty('--progress', '100%');
      }
      return;
    }
    const percent = Math.floor(completed / total * 100);
    if (progressBar.getAttribute('aria-valuenow') === String(percent)) return;
    checkingTitle.textContent = 'Скачивание обновления…';
    checkingDescription.textContent = `Загружено ${percent} %`;
    progressBar.setAttribute('aria-valuenow', String(percent));
    progressBar.style.setProperty('--progress', `${percent}%`);
  };
  try { await invoke('install_launcher_update', { progress }); }
  catch (error) { showError(error, true); }
};

async function checkForUpdates() {
  applySavedAccent();
  const [result] = await Promise.all([
    invoke<Check>('check_launcher_update').catch(() => null),
    new Promise(resolve => window.setTimeout(resolve, 350)),
  ]);
  if (result?.error) {
    showError(result.error, false);
  } else if (result?.version) {
    document.querySelector('#update-version')!.textContent = result.version;
    showOffer();
  } else {
    await openLauncher();
  }
}

void checkForUpdates();
