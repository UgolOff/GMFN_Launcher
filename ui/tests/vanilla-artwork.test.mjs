import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadVanillaArtwork, loadVanillaBanner } from '../src/vanilla-artwork.ts';

test('подбирает официальный арт по ID версии', async (t) => {
  const url = 'https://launchercontent.mojang.com/v2/javaPatchNotes.json';
  t.mock.method(globalThis, 'fetch', async (request) => {
    assert.equal(request, url);
    return Response.json({ entries: [
      { version: '1.21.4', image: { url: '/v2/images/garden.jpg' }, contentPath: 'javaPatchNotes/garden.json' },
      { version: '1.20.1', image: { url: '/v2/images/trails.jpg' }, contentPath: '../wrong.json' },
      { version: '1.18.2', image: { url: '/v2/images/../../unexpected.jpg' } },
      null,
    ] });
  });

  assert.deepEqual(await loadVanillaArtwork(), new Map([
    ['1.21.4', { thumbnail: 'https://launchercontent.mojang.com/v2/images/garden.jpg', contentPath: 'javaPatchNotes/garden.json' }],
    ['1.20.1', { thumbnail: 'https://launchercontent.mojang.com/v2/images/trails.jpg' }],
  ]));
});

test('берёт шапку из официальной статьи, пропуская превью и чужие адреса', async (t) => {
  const origin = 'https://launchercontent.mojang.com';
  t.mock.method(globalThis, 'fetch', async (request) => {
    assert.equal(request, `${origin}/v2/javaPatchNotes/garden.json`);
    return Response.json({ body: `
      <img src="/v2/images/garden.jpg">
      <img src="https://example.com/v2/images/garden-hd.jpg">
      <img alt="Wide image"src=${origin}/v2/images/garden-hd.jpg>
    ` });
  });
  assert.equal(await loadVanillaBanner('javaPatchNotes/garden.json', `${origin}/v2/images/garden.jpg`), `${origin}/v2/images/garden-hd.jpg`);
});

test('нет изображения, если лента недоступна', async (t) => {
  t.mock.method(globalThis, 'fetch', async () => {
    throw new TypeError('Network error');
  });

  assert.equal((await loadVanillaArtwork()).size, 0);
});
