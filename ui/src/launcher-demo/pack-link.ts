import type { Pack, PackPreview, PackReference } from '../sharing';

const prefix = 'gmfn://p/';
const legacyPrefix = 'gmfn://pack/v1/';
export const maxLinkLength = 256 * 1024;
const maxManifestBytes = 512 * 1024;
const unsafeText = /[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u;
const hintLength = 16;
const idFormat = 3;
const loaderIds = { forge: 1, fabric: 4, quilt: 5, neoforge: 6 } as const;
type PackFile = Pack['files'][number];
type Pin = NonNullable<PackFile['pin']>;
type FileRow = [PackFile['kind'], string, number, string | [Pin['source'], string, string]];
type FileTable = [names: string, sizeDeltas: number[], selectors: string, versions: string];
type Manifest = { v: string; n?: string; l?: [NonNullable<Pack['loader']>['kind'], string]; f?: FileRow[]; h?: string };
type ShortManifest = [minecraft: string, name?: string | null, loader?: Manifest['l'] | null, table?: [string, FileTable]];

const fileKinds: Readonly<Record<string, PackFile['kind'] | undefined>> = { m: 'mod', r: 'resourcepack', s: 'shader' };
const sources: Readonly<Record<string, Pin['source'] | undefined>> = { m: 'modrinth', c: 'curseforge' };

function fileTable(rows: FileRow[]): FileTable {
  const names = [], sizeDeltas = [], selectors = [], versions = [];
  let previousSize = 0;
  for (const [kind, name, size, origin] of rows) {
    names.push(kind[0] + name);
    sizeDeltas.push(size - previousSize);
    previousSize = size;
    if (typeof origin === 'string') {
      selectors.push(origin);
      versions.push('');
    } else {
      selectors.push(origin[1]);
      versions.push(origin[0][0] + origin[2]);
    }
  }
  return [names.join('|'), sizeDeltas, selectors.join('|'), versions.join('|')];
}

function tableRows(table: FileTable): FileRow[] {
  if (!Array.isArray(table) || table.length !== 4) throw new Error();
  const [names, sizeDeltas, selectors, versions] = table;
  if (!Array.isArray(sizeDeltas) || !sizeDeltas.length || sizeDeltas.length > 512) throw new Error();
  const [taggedNames, ids, pins] = [names, selectors, versions].map(column => {
    if (typeof column !== 'string') throw new Error();
    const cells = column.split('|', sizeDeltas.length + 1);
    if (cells.length !== sizeDeltas.length) throw new Error();
    return cells;
  });
  let size = 0;
  return sizeDeltas.map((delta, i) => {
    if (!Number.isSafeInteger(delta)) throw new Error();
    size += delta;
    const name = taggedNames[i], id = ids[i], pin = pins[i];
    const kind = fileKinds[name[0]], source = sources[pin[0]];
    if (!kind || (pin && !source)) throw new Error();
    return [kind, name.slice(1), size, source ? [source, id, pin.slice(1)] : id];
  });
}

function validIdentifier(value: unknown) {
  return typeof value === 'string' && /^[a-z0-9_.+-]{1,180}$/i.test(value) && value !== '.' && value !== '..';
}

function validHash(file: PackFile, compact: boolean) {
  if (file.sha512 !== undefined) return typeof file.sha512 === 'string' && /^[a-f0-9]{128}$/.test(file.sha512) && file.sha512Prefix === undefined;
  if (!compact) return false;
  if (file.pin) return file.sha512Prefix === undefined;
  return typeof file.sha512Prefix === 'string' && file.sha512Prefix.length === hintLength && /^[a-f0-9]+$/.test(file.sha512Prefix);
}

function validFile(file: PackFile, loader: Pack['loader'], compact: boolean) {
  return file && validHash(file, compact) && (file.kind === 'mod' ? !!loader : file.kind === 'shader' || file.kind === 'resourcepack') &&
    typeof file.name === 'string' && !unsafeText.test(file.name) && !/[\\/:*?"<>|]/.test(file.name) &&
    file.name.toLowerCase().endsWith(file.kind === 'mod' ? '.jar' : '.zip') &&
    Number.isSafeInteger(file.size) && file.size > 0 && file.size <= 4 * 1024 ** 3 &&
    (file.pin == null || ((file.pin.source === 'modrinth' || file.pin.source === 'curseforge') &&
      validIdentifier(file.pin.project) && validIdentifier(file.pin.version)));
}

function unpack(manifest: Manifest | ShortManifest): Pack {
  if (Array.isArray(manifest)) {
    if (!manifest.length || manifest.length > 4) throw new Error();
    const [v, n, l, table] = manifest;
    if (table != null && (!Array.isArray(table) || table.length !== 2)) throw new Error();
    manifest = { v, n: n ?? undefined, l: l ?? undefined, h: table?.[0], f: table == null ? undefined : tableRows(table[1]) };
  }
  if (Object.keys(manifest).some(key => !['v', 'n', 'l', 'f', 'h'].includes(key)) ||
      (manifest.l != null && (!Array.isArray(manifest.l) || manifest.l.length !== 2)) ||
      (manifest.f !== undefined && (!Array.isArray(manifest.f) || manifest.f.length > 512))) throw new Error();
  const files = (manifest.f ?? []).map(row => {
    if (!Array.isArray(row) || row.length !== 4) throw new Error();
    const [kind, name, size, origin] = row;
    if (typeof origin === 'string') return { kind, name, size, ...(origin.length === hintLength ? { sha512Prefix: origin } : { sha512: origin }) };
    if (!Array.isArray(origin) || origin.length !== 3) throw new Error();
    return { kind, name, size, pin: { source: origin[0], project: origin[1], version: origin[2] } };
  });
  if (files.length) {
    if (typeof manifest.h !== 'string' || manifest.h.length !== 43 || decodeBase64url(manifest.h).length !== 32) throw new Error();
  } else if (manifest.h != null) throw new Error();
  const loader = manifest.l ? { kind: manifest.l[0], version: manifest.l[1] } : null;
  return { name: manifest.n ?? manifest.v, minecraft: manifest.v, loader, files, filesHash: manifest.h };
}

function unpackIds(value: unknown): PackPreview {
  if (!Array.isArray(value) || value.length !== 5) throw new Error();
  const [minecraft, name, loader, filesHash, records] = value;
  if (typeof filesHash !== 'string' || filesHash.length !== 43 || decodeBase64url(filesHash).length !== 32 ||
      !Array.isArray(records) || !records.length || records.length > 512) throw new Error();
  let selected: Pack['loader'] = null;
  if (loader !== null) {
    if (!Array.isArray(loader) || loader.length !== 2) throw new Error();
    const kind = (Object.keys(loaderIds) as (keyof typeof loaderIds)[]).find(key => loaderIds[key] === loader[0]);
    if (!kind) throw new Error();
    selected = {kind, version: loader[1]};
  }
  const pins = new Set<string>();
  const files = records.map((record): PackReference | PackFile => {
    if (typeof record === 'string') {
      const match = /^([mrsMRS])([a-zA-Z0-9_.+-]+)(?:~([0-9a-f]{1,128}))?$/.exec(record);
      if (!match || !validIdentifier(match[2])) throw new Error();
      const [, tag, version, selector] = match;
      const source = tag === tag.toUpperCase() ? 'curseforge' : 'modrinth';
      if (source === 'curseforge' && (selector || !/^[1-9]\d{0,19}$/.test(version) || BigInt(version) > 0xffffffffffffffffn)) throw new Error();
      const key = `${source}:${version}`;
      if (pins.has(key)) throw new Error();
      pins.add(key);
      return {kind: fileKinds[tag.toLowerCase()]!, reference: {source, version, ...(selector && {selector})}};
    }
    if (!Array.isArray(record) || record.length !== 4) throw new Error();
    const [tag, name, size, hash] = record;
    const kind = fileKinds[tag];
    if (!kind || typeof hash !== 'string') throw new Error();
    return {kind, name, size, ...(hash.length === hintLength ? {sha512Prefix: hash} : {sha512: hash})};
  });
  return {name: name ?? minecraft, minecraft, loader: selected, filesHash, files};
}

function base64url(bytes: ArrayBuffer) {
  return btoa(Array.from(new Uint8Array(bytes), byte => String.fromCharCode(byte)).join(''))
    .replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
}

function decodeBase64url(value: string) {
  const bytes = Uint8Array.from(atob(value.replaceAll('-', '+').replaceAll('_', '/')), char => char.charCodeAt(0));
  if (base64url(bytes.buffer) !== value) throw new Error('Повреждённая ссылка GMFN.');
  return bytes;
}

export async function previewPack(link: string): Promise<PackPreview> {
  if (link.length > maxLinkLength) throw new Error('Ссылка слишком велика.');
  link = link.trim();
  const compact = link.startsWith(prefix);
  if (!compact && !link.startsWith(legacyPrefix)) throw new Error('Ожидалась ссылка GMFN на сборку.');
  const payload = link.slice(compact ? prefix.length : legacyPrefix.length);

  let pack: PackPreview;
  let ids = false;
  try {
    const compressed = decodeBase64url(payload);
    let size = 0;
    const limit = new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, controller) {
        size += chunk.byteLength;
        if (size > maxManifestBytes) throw new Error();
        controller.enqueue(chunk);
      },
    });
    const decoded = new Blob([compressed]).stream().pipeThrough(new DecompressionStream('deflate')).pipeThrough(limit);
    const bytes = new Uint8Array(await new Response(decoded).arrayBuffer());
    ids = compact && bytes[0] === idFormat;
    const json = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(ids ? bytes.subarray(1) : bytes));
    if (!compact && json.filesHash !== undefined) throw new Error();
    pack = ids ? unpackIds(json) : compact ? unpack(json) : json;
  } catch {
    throw new Error('Манифест сборки повреждён или слишком велик.');
  }

  const name = typeof pack?.name === 'string' ? pack.name.trim() : '';
  const loader = pack?.loader ?? null;
  if (!name || [...name].length > 128 || unsafeText.test(name) ||
      typeof pack?.minecraft !== 'string' || !/^[a-z0-9 ._+-]{1,180}$/i.test(pack.minecraft) ||
      (loader !== null && (!['fabric', 'quilt', 'forge', 'neoforge'].includes(loader.kind) || !validIdentifier(loader.version))) ||
      !Array.isArray(pack.files) || pack.files.length > 512 || !pack.files.every(file => file && ('reference' in file ? ids && (file.kind !== 'mod' || !!loader) : validFile(file, loader, compact))) ||
      pack.files.reduce((bytes, file) => bytes + ('reference' in file ? 0 : file.size), 0) > 16 * 1024 ** 3) throw new Error('Некорректный манифест сборки.');
  return { name, minecraft: pack.minecraft, loader, files: pack.files, filesHash: pack.filesHash };
}

async function compress(value: unknown, tagged = false) {
  const blob = new Blob([...(tagged ? [Uint8Array.of(idFormat)] : []), JSON.stringify(value)]);
  if (blob.size > maxManifestBytes) throw new Error('Манифест слишком велик.');
  return new Response(blob.stream().pipeThrough(new CompressionStream('deflate'))).arrayBuffer();
}

function linkFor(bytes: ArrayBuffer) {
  const link = prefix + base64url(bytes);
  if (link.length > maxLinkLength) throw new Error('Ссылка слишком велика.');
  return link;
}

function compressIds(pack: PackPreview, hash: string, records: unknown[]) {
  return compress([pack.minecraft, pack.name === pack.minecraft ? null : pack.name,
    pack.loader && [loaderIds[pack.loader.kind], pack.loader.version], hash, records], true);
}

function token(kind: PackFile['kind'], {source, version, selector}: PackReference['reference']) {
  return source === 'curseforge' ? kind[0].toUpperCase() + version : kind[0] + version + (selector ? `~${selector}` : '');
}

function fullyResolved(pack: PackPreview): pack is Pack {
  return pack.files.every(f => !('reference' in f));
}

export async function encodePack(pack: PackPreview) {
  if (!fullyResolved(pack)) {
    if (!pack.filesHash) throw new Error('Нет контрольной суммы сборки.');
    const records = pack.files.map(f => {
      if ('reference' in f) return token(f.kind, f.reference);
      if (f.pin) throw new Error('Для каталожного файла нужен ID из ссылки.');
      return [f.kind[0], f.name, f.size, f.sha512 ?? f.sha512Prefix];
    });
    return linkFor(await compressIds(pack, pack.filesHash, records));
  }
  const manifest: Manifest = { v: pack.minecraft };
  if (pack.name !== pack.minecraft) manifest.n = pack.name;
  if (pack.loader) manifest.l = [pack.loader.kind, pack.loader.version];
  if (pack.files.length) {
    const seen = new Set<string>(), repeated = new Set<string>();
    for (const file of pack.files.filter(file => !file.pin)) {
      const hint = (file.sha512 ?? file.sha512Prefix)!.slice(0, hintLength);
      if (seen.has(hint)) repeated.add(hint);
      seen.add(hint);
    }
    manifest.f = pack.files.map(file => {
      if (file.pin) return [file.kind, file.name, file.size, [file.pin.source, file.pin.project, file.pin.version]];
      const hex = (file.sha512 ?? file.sha512Prefix)!;
      const hint = hex.slice(0, hintLength);
      return [file.kind, file.name, file.size, repeated.has(hint) ? hex : hint];
    });
    if (!pack.filesHash && pack.files.some(file => !file.sha512)) throw new Error('Нет контрольной суммы сборки.');
    manifest.h = pack.filesHash ?? base64url(await crypto.subtle.digest('SHA-256',
      new TextEncoder().encode(pack.files.map(file => file.sha512).join(''))));
  }
  const short: ShortManifest = [manifest.v];
  if (manifest.n !== undefined || manifest.l || manifest.f) short.push(manifest.n ?? null);
  if (manifest.l || manifest.f) short.push(manifest.l ?? null);
  if (manifest.f) short.push([manifest.h!, fileTable(manifest.f)]);
  const variants = [compress(manifest), compress(short)];
  // Browser imports without a full Modrinth digest still need the old filename to select a file.
  if (manifest.f && pack.files.some(f => f.pin) && pack.files.every(f => !f.pin || (f.pin.source === 'modrinth' ? !!f.sha512 : /^[1-9]\d{0,18}$/.test(f.pin.version)))) {
    const records = manifest.f.map(([kind, name, size, origin], i) => {
      if (typeof origin === 'string') return [kind[0], name, size, origin];
      return token(kind, {source: origin[0], version: origin[2], selector: pack.files[i].sha512?.slice(0, hintLength)});
    });
    variants.push(compressIds(pack, manifest.h!, records));
  }
  const best = (await Promise.all(variants)).reduce((a, b) => b.byteLength < a.byteLength ? b : a);
  return linkFor(best);
}
