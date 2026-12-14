import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { test } from 'node:test';
import { deflateSync } from 'node:zlib';
import { encodePack, previewPack } from '../src/launcher-demo/pack-link.ts';

const wireLink = (prefix, data) => prefix + deflateSync(JSON.stringify(data)).toString('base64url');
const sha512 = text => createHash('sha512').update(text).digest('hex');

test('старую ссылку можно переслать в компактном формате с теми же версиями и контрольной суммой', async () => {
  const files = [
    { kind: 'mod', name: 'iris.jar', size: 18004, sha512: sha512('catalog'), pin: { source: 'modrinth', project: 'YL57xq9U', version: 'Ca054sTe' } },
    { kind: 'shader', name: 'Свет.zip', size: 4 * 1024 ** 3, sha512: sha512('manual') },
    { kind: 'resourcepack', name: 'День.ZIP', size: 19, sha512: sha512('curse'), pin: { source: 'curseforge', project: '000123', version: '007' } },
  ];
  const pack = { name: 'Моя | сборка', minecraft: '1.21.4', loader: { kind: 'fabric', version: '0.16.10' }, files };
  const old = wireLink('gmfn://pack/v1/', pack);
  const short = await encodePack(await previewPack(old));
  const hash = createHash('sha256').update(files.map(f => f.sha512).join('')).digest('base64url');
  const rows = files.map(f => [f.kind, f.name, f.size, f.pin ? [f.pin.source, f.pin.project, f.pin.version] : f.sha512.slice(0, 16)]);
  const previous = wireLink('gmfn://p/', { v: pack.minecraft, n: pack.name, l: ['fabric', '0.16.10'], f: rows, h: hash });
  assert.ok(short.startsWith('gmfn://p/') && short.length < previous.length && previous.length < old.length);
  const decoded = await previewPack(short);
  assert.deepEqual(decoded, { ...pack, filesHash: hash, files: files.map(({ sha512, ...file }) =>
    file.pin ? file : { ...file, sha512Prefix: sha512.slice(0, 16) }) });
  assert.deepEqual(await previewPack(previous), decoded);
  assert.deepEqual(await previewPack(await encodePack(decoded)), decoded);
});

test('короткие ссылки без файлов сохраняют версию, а ссылки без обязательной проверки отклоняются', async () => {
  const vanilla = { name: '1.21.4', minecraft: '1.21.4', loader: null, files: [] };
  const link = await encodePack(vanilla);
  assert.ok(link.length < wireLink('gmfn://p/', { v: vanilla.minecraft }).length);
  assert.ok(link.length * 2 < wireLink('gmfn://pack/v1/', vanilla).length);
  assert.equal((await previewPack(link)).name, vanilla.name);
  const file = ['shader', 'light.zip', 42, '0123456789abcdef'];
  for (const manifest of [{ v: '1.21.4', f: [file] }, { v: '1.21.4', f: [file], h: 'bad' }, { v: '1.21.4', url: 'https://example.org' }]) {
    await assert.rejects(previewPack(wireLink('gmfn://p/', manifest)));
  }
  await assert.rejects(previewPack(link.slice(0, -2)));
});

test('таблица файлов требует полных столбцов, корректных типов, размеров и контрольной суммы', async () => {
  const hash = Buffer.alloc(32).toString('base64url');
  const table = ['slight.zip', [42], '0123456789abcdef', ''];
  for (const entry of [
    [null, table], [hash, ['slight.zip|rother.zip', [42], table[2], '']],
    [hash, ['xlight.zip', [42], table[2], '']], [hash, ['slight.zip', [42], 'project', 'xversion']],
    [hash, ['slight.zip', [-1], table[2], '']], [hash, ['slight.zip', [2 ** 32 + 1], table[2], '']],
    [hash, ['s../light.zip', [42], table[2], '']],
  ]) {
    await assert.rejects(previewPack(wireLink('gmfn://p/', ['1.21.4', null, null, entry])));
  }
});

test('демо читает ID обоих каталогов и локальные файлы без ключа и сети', async () => {
  const hash = Buffer.alloc(32).toString('base64url');
  const link = (records, loader = [4, '0.16.10']) => 'gmfn://p/' + deflateSync(Buffer.concat([
    Buffer.from([3]), Buffer.from(JSON.stringify(['1.21.4', 'Друзья', loader, hash, records]))
  ])).toString('base64url');
  const local = ['r', 'Текстуры.zip', 42, '0123456789abcdef'];
  const pack = await previewPack(link(['mAbC12345~abcf', local, 'S37']));
  assert.equal(pack.loader.kind, 'fabric');
  assert.deepEqual(pack.files, [
    {kind:'mod', reference:{source:'modrinth', version:'AbC12345', selector:'abcf'}},
    {kind:'resourcepack', name:'Текстуры.zip', size:42, sha512Prefix:local[3]},
    {kind:'shader', reference:{source:'curseforge', version:'37'}}
  ]);
  assert.deepEqual(await previewPack(await encodePack(pack)), pack);
  for (const invalid of [['M37~abc'], ['mabc~'], ['sabc','mabc'], ['S0'], [['r','../file.zip',1,local[3]]]]) {
    await assert.rejects(previewPack(link(invalid)));
  }
  await assert.rejects(previewPack(link(['mabc'], null)));
});
