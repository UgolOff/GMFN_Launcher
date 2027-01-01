const artworkOrigin = 'https://launchercontent.mojang.com';
const patchNotesUrl = `${artworkOrigin}/v2/javaPatchNotes.json`;

export type VanillaArtwork = { thumbnail: string; contentPath?: string };

export async function loadBedrockArtwork() {
  const cover = 'https://www.minecraft.net/content/dam/minecraftnet/games/minecraft/key-art/Minecraft_DeepFreeze_NetBlog_1170x500.jpg';
  try {
    const response = await fetch(`${artworkOrigin}/v2/bedrockPatchNotes.json`, { signal: AbortSignal.timeout(8000) });
    if (!response.ok) return { banner: cover };
    const feed: { entries: { patchNoteType: string; image?: { url?: string }; contentPath?: string }[] } = await response.json();
    const entry = feed.entries.find(note => note.patchNoteType === 'retail' && artworkUrl(note.image?.url));
    const thumbnail = artworkUrl(entry?.image?.url);
    if (!thumbnail) return { banner: cover };
    const path = entry?.contentPath;
    const banner = path && /^bedrockPatchNotes\/[\w-]+\.json$/.test(path)
      ? await loadVanillaBanner(path, thumbnail) : undefined;
    return { banner: banner ?? cover };
  } catch {
    return { banner: cover };
  }
}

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
