import type { PlayInstance } from '../play-screen';

const sessionPrefix = 'gmfn-demo-session:';
type Session = { instanceId: string; versionId: string; durationMs: number; launchedAt?: number };
export type VersionActivity = { count: number; lastLaunch?: number };

function readSession(value: string | null): Session | undefined {
  if (!value) return;
  try {
    const session = JSON.parse(value) as Partial<Session> | null;
    if (typeof session?.instanceId === 'string' && session.instanceId &&
        typeof session.versionId === 'string' && session.versionId &&
        typeof session.durationMs === 'number' && Number.isSafeInteger(session.durationMs) && session.durationMs >= 0) {
      const { instanceId, versionId, durationMs, launchedAt } = session;
      const validDate = typeof launchedAt === 'number' && Number.isFinite(new Date(launchedAt).getTime());
      return { instanceId, versionId, durationMs, launchedAt: validDate ? launchedAt : undefined };
    }
  } catch { /* Ignore malformed storage entries. */ }
}

export function showDuration(element: Element, durationMs: number) {
  const seconds = Math.floor(durationMs / 1000);
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const label = hours ? `${hours} ч ${minutes % 60} мин`
    : minutes ? `${minutes} мин ${seconds % 60} с` : `${seconds} с`;
  if (element.textContent !== label) element.textContent = label;
}

export function renderVersionActivity(root: HTMLElement, activity: Map<string, VersionActivity>) {
  const popularVersion = root.querySelector('#demo-popular-version')!;
  const versions = root.querySelector<HTMLTableSectionElement>('.demo-version-statistics tbody')!;
  const noVersions = root.querySelector<HTMLElement>('#demo-no-version-launches')!;
  const counts = new Intl.NumberFormat('ru');
  const dates = new Intl.DateTimeFormat('ru', { dateStyle: 'short', timeStyle: 'short' });
  const ranking = [...activity].sort(([a, x], [b, y]) => y.count - x.count || a.localeCompare(b, 'ru', { numeric: true }));
  const highest = ranking[0]?.[1].count;
  popularVersion.textContent = highest ? ranking.filter(([, stats]) => stats.count === highest).map(([v]) => v).join(', ') : '—';
  versions.replaceChildren();
  for (const [version, { count, lastLaunch }] of ranking) {
    const row = versions.insertRow();
    const heading = document.createElement('th');
    heading.scope = 'row'; heading.textContent = version; row.append(heading);
    row.insertCell().textContent = counts.format(count);
    const cell = row.insertCell();
    if (lastLaunch === undefined) cell.textContent = '—';
    else {
      const date = new Date(lastLaunch), time = document.createElement('time');
      time.dateTime = date.toISOString(); time.textContent = dates.format(date); cell.append(time);
    }
  }
  versions.closest('table')!.hidden = !ranking.length;
  noVersions.hidden = !!ranking.length;
}

export function mountDemoStatistics(root: HTMLElement, getInstances: () => readonly PlayInstance[], status: HTMLElement) {
  const launch = root.querySelector<HTMLButtonElement>('#launch-button')!;
  const path = launch.querySelector('path')!;
  const playIcon = path.getAttribute('d')!;
  const launchLabel = launch.querySelector('span')!;
  const totalTime = root.querySelector('#demo-total-playtime')!;
  const sessions = new Map<string, Session>();
  const durations = new Map<string, number>();
  let totalDuration = 0;
  let active: { key: string; session: Session; startedAt: number } | undefined;
  let timer: number | undefined;
  let storage: Storage | undefined;

  try {
    storage = window.localStorage;
    for (const key of Object.keys(storage)) {
      if (!key.startsWith(sessionPrefix)) continue;
      const session = readSession(storage.getItem(key));
      if (session) sessions.set(key, session);
    }
  } catch (error) { console.warn('Не удалось прочитать статистику', error); }

  function elapsed() {
    return active ? Math.floor(performance.now() - active.startedAt) : 0;
  }

  function renderDurations() {
    const current = elapsed();
    const durationFor = (id: string | undefined) => (durations.get(id ?? '') ?? 0) + (id === active?.session.instanceId ? current : 0);
    showDuration(totalTime, totalDuration + current);
    for (const card of root.querySelectorAll<HTMLButtonElement>('#instance-list [data-instance-id]')) {
      showDuration(card.querySelector('.demo-card-playtime span')!, durationFor(card.dataset.instanceId));
    }
    for (const frame of root.querySelectorAll<HTMLIFrameElement>('.demo-build-editor-frame')) {
      const time = frame.contentDocument?.getElementById('overview-playtime');
      if (time) {
        showDuration(time, durationFor(frame.dataset.instanceId));
        time.parentElement!.hidden = false;
      }
    }
  }

  function render() {
    const activity = new Map<string, VersionActivity>();
    for (const { versionId } of getInstances()) activity.set(versionId, { count: 0 });
    durations.clear();
    totalDuration = 0;
    for (const { instanceId, versionId, durationMs, launchedAt } of sessions.values()) {
      durations.set(instanceId, (durations.get(instanceId) ?? 0) + durationMs);
      totalDuration += durationMs;
      const version = activity.get(versionId) ?? { count: 0 };
      version.count++;
      if (launchedAt !== undefined) version.lastLaunch = Math.max(version.lastLaunch ?? launchedAt, launchedAt);
      activity.set(versionId, version);
    }

    renderVersionActivity(root, activity);
    renderDurations();
  }

  function record(key: string, session: Session) {
    sessions.set(key, session);
    try { storage?.setItem(key, JSON.stringify(session)); }
    catch (error) { console.warn('Не удалось сохранить статистику', error); }
    render();
  }

  function finish() {
    if (!active) return;
    const { key, session } = active;
    const durationMs = elapsed();
    active = undefined;
    window.clearInterval(timer);
    record(key, { ...session, durationMs });
    launchLabel.textContent = 'Играть';
    path.setAttribute('d', playIcon);
    status.textContent = 'Сессия завершена.';
  }

  window.addEventListener('pagehide', finish);
  window.addEventListener('storage', event => {
    const { key, newValue } = event;
    if (event.storageArea !== storage || (key && !key.startsWith(sessionPrefix))) return;
    if (key === null) sessions.clear();
    else {
      const session = readSession(newValue);
      if (session) sessions.set(key, session);
      else sessions.delete(key);
    }
    render();
  });
  root.addEventListener('load', event => {
    if (event.target instanceof HTMLIFrameElement && event.target.matches('.demo-build-editor-frame')) renderDurations();
  }, true);
  render();

  function launchInstance(id: string) {
    if (active) { finish(); return; }
    const instance = getInstances().find(item => item.id === id);
    if (!instance) return;
    const session = { instanceId: id, versionId: instance.versionId, durationMs: 0, launchedAt: Date.now() };
    // A separate key per launch lets tabs finish independently without overwriting each other's times.
    active = { key: sessionPrefix + crypto.randomUUID(), session, startedAt: performance.now() };
    record(active.key, session);
    launchLabel.textContent = 'Завершить';
    path.setAttribute('d', 'M3 3h10v10H3z');
    status.textContent = `Таймер сессии «${instance.name}» запущен.`;
    timer = window.setInterval(renderDurations, 1000);
  }

  return { launchInstance, render };
}
