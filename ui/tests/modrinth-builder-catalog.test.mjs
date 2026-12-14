import assert from 'node:assert/strict';
import { test } from 'node:test';
import { loadDependencyNames, loadProjectVersions, searchProjects } from '../src/builder/modrinth.ts';

test('поиск и версии ограничены версией и загрузчиком сборки, последний релиз рекомендуется первым', async (t) => {
  const target = { versionId: '1.20.1', loader: 'forge' };
  t.mock.method(globalThis, 'fetch', async (request) => {
    const url = new URL(request);
    if (url.pathname === '/v2/search') {
      assert.deepEqual(JSON.parse(url.searchParams.get('facets')), [
        ['project_type:mod'], ['versions:1.20.1'], ['categories:forge'],
        ['client_side:required', 'client_side:optional'], ['categories:optimization', 'categories:utility'],
      ]);
      assert.equal(url.searchParams.get('offset'), '20');
      assert.equal(url.searchParams.get('index'), 'downloads');
      return Response.json({ hits: [], total_hits: 0 });
    }
    assert.equal(url.pathname, '/v2/project/iris/version');
    assert.deepEqual(JSON.parse(url.searchParams.get('game_versions')), ['1.20.1']);
    assert.deepEqual(JSON.parse(url.searchParams.get('loaders')), ['forge']);
    const file = { project_id: 'iris', game_versions: ['1.20.1'], loaders: ['forge'], files: [{filename: 'iris.jar'}], version_type: 'release' };
    return Response.json([
      { ...file, id: 'old', date_published: '2025-02-14T00:00:00Z' },
      { ...file, id: 'beta', date_published: '2025-03-01T00:00:00Z', version_type: 'beta' },
      { ...file, id: 'new', date_published: '2025-02-20T00:00:00Z' },
      { ...file, id: 'wrong-loader', loaders: ['fabric'] },
      { ...file, id: 'wrong-game', game_versions: ['1.21.4'] },
      { ...file, id: 'no-jar', files: [{filename: 'pack.zip'}] },
    ]);
  });
  const { signal } = new AbortController();
  await searchProjects(target, 'mod', 'iris', [['optimization', 'utility']], 'downloads', 20, signal);
  assert.deepEqual((await loadProjectVersions(target, 'mod', 'iris', signal)).map(({ id }) => id), ['new', 'old', 'beta']);
});

test('альтернативные версии Minecraft берутся из файлов проекта для того же загрузчика', async (t) => {
  t.mock.method(globalThis, 'fetch', async request => {
    const url = new URL(request);
    assert.equal(url.searchParams.has('game_versions'), false);
    assert.deepEqual(JSON.parse(url.searchParams.get('loaders')), ['fabric']);
    const file = { project_id: 'demo', loaders: ['fabric'], files: [{filename: 'demo.jar'}] };
    return Response.json([{ ...file, game_versions: ['1.20.1'] }, { ...file, loaders: ['forge'], game_versions: ['1.21.4'] }]);
  });
  const available = await loadProjectVersions({ loader: 'fabric' }, 'mod', 'demo', new AbortController().signal);
  assert.deepEqual(available.flatMap(v => v.game_versions), ['1.20.1']);
});

test('шейдеры и ресурспаки учитывают группы фильтров без ограничения по загрузчику', async (t) => {
  const target = { versionId: '1.21.4', loader: 'fabric' };
  const { signal } = new AbortController();
  const urls = [];
  t.mock.method(globalThis, 'fetch', async (request) => {
    const url = new URL(request);
    urls.push(url);
    return Response.json(url.pathname === '/v2/search' ? { hits: [], total_hits: 0 } : []);
  });

  for (const [kind, filters] of [
    ['shader', [['low', 'medium'], ['bloom']]],
    ['resourcepack', [['32x'], ['gui', 'items']]],
  ]) {
    await searchProjects(target, kind, '', filters, 'relevance', 0, signal);
    await loadProjectVersions(target, kind, 'example', signal);
    const [search, versions] = urls.splice(0);
    assert.deepEqual(JSON.parse(search.searchParams.get('facets')), [
      [`project_type:${kind}`], ['versions:1.21.4'], ...filters.map(group => group.map(name => `categories:${name}`)),
    ]);
    assert.deepEqual(JSON.parse(versions.searchParams.get('game_versions')), ['1.21.4']);
    assert.equal(versions.searchParams.has('loaders'), false);
  }
});

test('закреплённая версия зависимости показывает название даже без ID проекта', async (t) => {
  t.mock.method(globalThis, 'fetch', async (request) => {
    const url = new URL(request);
    const ids = JSON.parse(url.searchParams.get('ids'));
    if (url.pathname === '/v2/versions') {
      assert.deepEqual(ids, ['QuV9hMgB']);
      return Response.json([{ id: 'QuV9hMgB', project_id: 'AANobbMI', version_number: '0.6.9' }]);
    }
    assert.equal(url.pathname, '/v2/projects');
    assert.deepEqual(ids, ['AANobbMI']);
    return Response.json([{ id: 'AANobbMI', title: 'Sodium', icon_url: null }]);
  });
  const { signal } = new AbortController();
  const resolved = await loadDependencyNames([{ project_id: null, version_id: 'QuV9hMgB' }], signal);
  assert.equal(resolved[0].project.title, 'Sodium');
  assert.equal(resolved[0].version, '0.6.9');
});
