const artworkOrigin = 'https://launchercontent.mojang.com';
const patchNotesUrl = `${artworkOrigin}/v2/javaPatchNotes.json`;

export type VanillaArtwork = { thumbnail: string; contentPath?: string };

type PatchNotes = {
  entries?: Array<{ version?: unknown; image?: { url?: unknown }; contentPath?: unknown } | null>;
};

function artworkUrl(path: unknown) {
  if (typeof path !== 'string' || !path) return;
  const url = URL.parse(path, patchNotesUrl);
  if (url?.origin === artworkOrigin && url.pathname.startsWith('/v2/images/')) return url.href;
}

export async function loadVanillaArtwork(): Promise<Map<string, VanillaArtwork>> {
  const artwork = new Map<string, VanillaArtwork>();

  try {
    const response = await fetch(patchNotesUrl);
    if (!response.ok) return artwork;

    const feed: PatchNotes | null = await response.json();
    if (!Array.isArray(feed?.entries)) return artwork;

    for (const entry of feed.entries) {
      const version = entry?.version;
      const thumbnail = artworkUrl(entry?.image?.url);
      if (typeof version !== 'string' || !thumbnail) continue;
      const contentPath = entry?.contentPath;
      artwork.set(version, typeof contentPath === 'string' && /^javaPatchNotes\/[\w-]+\.json$/.test(contentPath)
        ? { thumbnail, contentPath } : { thumbnail });
    }
  } catch {
    // The neutral background remains available offline.
  }

  return artwork;
}

export async function loadVanillaBanner(contentPath: string, thumbnail: string) {
  try {
    const response = await fetch(new URL(contentPath, patchNotesUrl).href, { signal: AbortSignal.timeout(8000) });
    if (!response.ok) return;
    const note: { body?: unknown } | null = await response.json();
    if (typeof note?.body !== 'string') return;

    for (const [, src] of note.body.matchAll(/<img\b[^>]*?(?:\s|["'])src\s*=\s*["']?([^"'<>\s]+)/gi)) {
      const url = artworkUrl(src);
      if (url && url !== thumbnail) return url;
    }
  } catch {
    // If patch notes are unavailable, keep the thumbnail already shown.
  }
}
