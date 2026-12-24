// Offline image-update checks. Every credential and endpoint in this test is synthetic.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');
const vm = require('node:vm');
const crypto = require('node:crypto');
const { EventEmitter } = require('node:events');
const src = fs.readFileSync(
  path.join(__dirname, '../../crates/cavectl/src/lifecycle/connections.cjs'),
  'utf8',
);
const key = crypto.randomBytes(32);

function fixtures() {
  const settings = {
    defaultProvider: 'openai',
    providers: {
      openai: {
        baseUrl: 'https://chatgpt.com/backend-api/codex',
        adapter: 'openai-responses',
        authMode: 'forward',
        codexAccountMode: 'pool',
      },
      'caveman-local': {
        baseUrl: 'https://fixture.invalid/v1',
        adapter: 'openai-chat',
        authMode: 'key',
        apiKey: 'synthetic-key',
        allowPrivateNetwork: true,
        selectedModels: ['one', 'two'],
        liveModels: true,
        models: ['one', 'two', 'unselected'],
        defaultModel: 'one',
        modelContextWindows: { one: 8192, two: 65536 },
      },
      workshop: {
        baseUrl: 'http://workshop.invalid/v1',
        adapter: 'openai-responses',
        authMode: 'key',
        apiKey: 'fake-alpha',
        apiKeyPool: [{ key: 'fake-alpha' }, { key: 'fake-beta' }],
        headers: { 'X-Org': 'fixture-only' },
        allowPrivateNetwork: true,
        disabled: true,
        models: ['static'],
        liveModels: false,
      },
    },
    disabledModels: ['caveman-local/two'],
    codexAccounts: [{ id: 'test-account', email: 'fixture@example.invalid' }],
  };
  const rows = Object.entries(settings.providers).map(([name, p]) => {
    const { apiKey, apiKeyPool, headers, selectedModels, ...rest } = p;
    return { name, ...rest, hasApiKey: !!apiKey, hasHeaders: !!headers };
  });
  const preferences = '/state/catalog/preferences/' + 'a'.repeat(64) + '.json';
  const disk = {
    '/state/codex/auth.json': 'private',
    '/state/opencodex/codex-accounts.json': JSON.stringify({
      'test-account': {
        generation: 1,
        credential: {
          accessToken: 'mock-access',
          refreshToken: 'mock-refresh',
          chatgptAccountId: 'mock-identity',
        },
      },
    }),
    '/state/codex/config.toml': 'model_provider = "openai"',
    '/state/catalog/remote-pcs-v1.json': JSON.stringify([
      { device: 'test-pc', verifier: 'fixture-verifier' },
    ]),
    [preferences]: JSON.stringify({ model: 'caveman-local/one', revision: 3 }),
    '/run/secrets/admin-key': 'x'.repeat(32),
  };
  return { settings, rows, disk, preferences };
}

async function inspect(mutate = () => {}, challenge = key) {
  const data = fixtures();
  mutate(data);
  const { disk, settings, rows } = data;
  disk['/state/opencodex/config.json'] = JSON.stringify(settings);
  const stdin = Buffer.from(challenge);
  let requests = 0;
  const api = {
    get(options, cb) {
      assert.equal(options.hostname, '127.0.0.1');
      assert.equal(options.port, 10100);
      assert.equal(options.path, '/api/providers');
      assert.ok(options.headers.authorization.startsWith('Bearer '));
      assert.equal(++requests, 1);
      const res = Object.assign(new EventEmitter(), { statusCode: data.status ?? 200, destroy() {} });
      queueMicrotask(() => {
        cb(res);
        res.emit('data', Buffer.from(JSON.stringify(rows)));
        res.emit('end');
      });
      return new EventEmitter();
    },
  };
  const files = {
    readFileSync(file) {
      if (file === 0) return stdin;
      assert.notEqual(file, '/state/codex/auth.json');
      assert.ok(Object.hasOwn(disk, file));
      return disk[file];
    },
    existsSync(file) {
      return Object.hasOwn(disk, file) || file === '/state/catalog/preferences';
    },
    readdirSync(dir) {
      assert.equal(dir, '/state/catalog/preferences');
      return [path.basename(data.preferences), 'other.txt'];
    },
    lstatSync(file) {
      return {
        size: disk[file]?.length,
        isFile: () => !!disk[file],
        isDirectory: () => file === '/state/catalog/preferences',
      };
    },
  };
  const env = vm.createContext({
    require(name) {
      if (name === 'node:crypto') return crypto;
      if (name === 'node:http') return api;
      if (name === 'node:fs') return files;
      assert.fail('unexpected module');
    },
    Buffer,
    AbortSignal,
  });
  const entry = src.lastIndexOf('\nrun()');
  assert.ok(entry > 0);
  vm.runInContext(src.slice(0, entry), env);
  const result = await env.run();
  assert.equal(requests, 1);
  assert.ok(stdin.every((n) => n === 0));
  const body = JSON.stringify(result);
  for (const privateValue of [
    'test-pc',
    'test-account',
    'fixture',
    'synthetic',
    'workshop',
    'fake-beta',
    'caveman-local',
    '@',
    '127.0.0.1',
  ])
    assert.ok(!body.includes(privateValue));
  return body;
}

test('only a private one-update comparison leaves the runtime', async () => {
  const initial = await inspect();
  const d = JSON.parse(initial);
  assert.equal(d.providers.length, 3);
  assert.equal(d.accounts.length, 1);
  assert.equal(d.clients.length, 3);
  assert.ok(d.shared && d.main);
  assert.ok(initial === (await inspect()));
  assert.ok(initial !== (await inspect(undefined, crypto.randomBytes(32))));
});
test('pool refresh can rotate grants but losing a slot or changing its owner is detected', async () => {
  const file = '/state/opencodex/codex-accounts.json';
  const before = await inspect();
  const change = (update) =>
    inspect(({ disk }) => {
      const obj = JSON.parse(disk[file]);
      update(obj['test-account']);
      disk[file] = JSON.stringify(obj);
    });
  assert.ok(
    before ===
      (await change((record) => {
        record.generation++;
        record.credential.accessToken = 'rotated';
      })),
  );
  assert.ok(before !== (await change((record) => (record.credential.chatgptAccountId = 'another'))));
  assert.ok(before !== (await change((record) => (record.deletedAt = 123))));
  assert.ok(before !== (await inspect(({ disk }) => delete disk[file])));
});
test('live inventory can refresh, reorder and rotate without changing the connection', async () => {
  const before = await inspect();
  const after = await inspect(({ settings, rows }) => {
    settings.providers['caveman-local'].selectedModels.reverse();
    settings.providers['caveman-local'].models.push('new');
    settings.providers.workshop.apiKeyPool.reverse();
    settings.providers.workshop.apiKey = 'fake-beta';
    settings.codexAccounts[0].email = 'other@example.invalid';
    rows[1].models = ['temporarily-unavailable'];
    rows[1].discovery = { updatedAt: 100 };
    rows.reverse();
  });
  assert.ok(before === after);
});
test('same number of providers does not mask changed credentials or routing', async () => {
  const before = await inspect();
  for (const edit of [
    (p) => (p.baseUrl = 'https://different.invalid/v1'),
    (p) => (p.adapter = 'openai-responses'),
    (p) => (p.apiKey = 'changed'),
    (p) => (p.disabled = true),
    (p) => (p.authMode = 'forward'),
    (p) => (p.allowPrivateNetwork = false),
    (p) => (p.modelContextWindows.two = 128000),
    (p) => p.selectedModels.pop(),
    (p) => (p.defaultModel = 'two'),
  ])
    assert.ok(before !== (await inspect(({ settings }) => edit(settings.providers['caveman-local']))));
  for (const edit of [
    ({ settings }) => settings.providers.workshop.apiKeyPool.pop(),
    ({ settings }) => (settings.providers.workshop.headers['X-Org'] = 'other'),
    ({ settings }) => (settings.providers.workshop.models = []),
    ({ settings }) => (settings.providers.openai.codexAccountMode = 'direct'),
    ({ settings }) => (settings.defaultProvider = 'workshop'),
    ({ settings }) => (settings.disabledModels = []),
    ({ rows }) => (rows[1].disabled = true),
    ({ rows }) => (rows[2].baseUrl = 'http://different.invalid/v1'),
    ({ settings }) => (settings.codexAccounts = []),
    ({ disk }) => delete disk['/state/codex/auth.json'],
    ({ disk }) => delete disk['/state/catalog/remote-pcs-v1.json'],
    ({ disk, preferences }) => (disk[preferences] = '{}'),
  ])
    assert.ok(before !== (await inspect(edit)));
});
test('missing, ambiguous, inactive or unauthenticated provider replies fail closed', async () => {
  for (const edit of [
    ({ rows }) => rows.pop(),
    ({ rows }) => rows.push({ ...rows[1] }),
    ({ rows }) => (rows[1].hasApiKey = false),
    ({ rows }) => (rows[2].hasHeaders = false),
    ({ settings }) => (settings.providers = {}),
    (data) => (data.status = 302),
    (data) => (data.status = 401),
  ])
    await assert.rejects(inspect(edit));
});

test('update snapshots retain both model-derived and compact shared provider names', async () => {
  for (const [name, shared] of [['caveman-local-lab-code',true],['cvm-123abcdef',true],['regular',false]]) {
    const result = await inspect(({settings,rows}) => {
      settings.providers[name] = settings.providers['caveman-local'];
      delete settings.providers['caveman-local'];
      rows.find(row => row.name === 'caveman-local').name = name;
    });
    assert.equal(JSON.parse(result).shared,shared);
  }
});
