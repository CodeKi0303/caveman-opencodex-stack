// Offline contract tests. Only projected login state is inspected. Never
// start Codex, access a credential file, open a browser or contact a provider.
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const test = require('node:test');
const helpers = path.join(__dirname, '../../crates/cavectl/src/lifecycle');
const shared = fs.readFileSync(path.join(helpers, 'pod_tools.cjs'), 'utf8').split('run().then(')[0];
const oauth = fs.readFileSync(path.join(helpers, 'pod_oauth.cjs'), 'utf8');

function fixture(mocks = {}) {
  const context = vm.createContext({
    process: { env: { CLIENT_AUTH_MODE: 'server' }, argv: ['node', 'components'] },
    require(name) {
      if (Object.hasOwn(mocks, name)) return mocks[name];
      if (name === 'node:fs') return { existsSync: () => false };
      if (name === 'node:child_process') return { spawnSync: () => ({ status: 1 }) };
      if (name === 'node:dns') return { promises: {} };
      if (['node:url', 'node:net', 'node:crypto'].includes(name)) return require(name);
      throw new Error('unexpected dependency');
    },
    URL,
    AbortSignal,
    setTimeout,
    clearTimeout,
  });
  vm.runInContext(shared + '\n' + oauth, context);
  return context;
}
function eligible(id = 'other') {
  return { id, isMain: false, slotKind: 'pool', hasCredential: true, needsReauth: false, paused: false };
}

test('pool credentials do not require a native main login', async () => {
  const f = fixture();
  const main = { ...eligible('main'), slotKind: 'native-main', isMain: true };
  const roster = {
    accounts: [
      main,
      eligible(),
      { ...eligible(), paused: true },
      { ...eligible(), hasCredential: false },
      { ...eligible(), needsReauth: true },
      { ...eligible(), selectionExcludedReason: 'plan_excluded' },
    ],
  };
  const v = f.accountSummary(roster, false);
  assert.equal(v.poolTotal, 5);
  assert.equal(v.poolReady, 1);
  assert.equal(v.eligible, 1);
  assert.equal(v.roster, true);
  assert.equal(f.accountSummary(roster, true).eligible, 2);
  assert.equal(f.accountSummary(null, true).eligible, 0);
  assert.equal(f.accountSummary(null, false).roster, false);
  f.providers = async () => [
    {
      name: 'openai',
      baseUrl: 'https://chatgpt.com/backend-api/codex',
      authMode: 'forward',
      adapter: 'openai-responses',
      codexAccountMode: 'pool',
    },
  ];
  f.configuredForOpenAI = () => true;
  f.admin = async (p) => {
    assert.equal(p, 'codex-auth/accounts');
    return roster;
  };
  const result = await f.inspect();
  assert.equal(result.login, 'missing');
  assert.equal(result.eligible, 1);
  assert.equal(result.poolReady, 1);
  assert.ok(!Object.hasOwn(result, 'accounts'));
  // The probe must get past admission with a pool-only account.
  f.modelCatalog = async () => ({ models: [{ slug: 'test' }] });
  assert.equal((await f.prepareProbe('test')).local, false);
  f.admin = async () => ({ accounts: [] });
  await assert.rejects(f.prepareProbe('test'), /^Error: account$/);
});

test('cooldowns, pending validation and duplicate main slots are not routable', () => {
  const f = fixture();
  const rows = [
    { ...eligible(), health: { status: 'warning', reason: 'validation_pending' } },
    { ...eligible(), health: { status: 'cooldown', reason: 'quota' } },
    { ...eligible(), health: { status: 'reauth_required' } },
    { ...eligible(), selectionExcludedReason: 'duplicate_main' },
    { ...eligible(), validationPending: true },
    { ...eligible(), health: { status: 'healthy' } },
  ];
  const v = f.accountSummary({ accounts: rows }, false);
  assert.equal(v.poolTotal, 6);
  assert.equal(v.poolReady, 1);
  assert.equal(v.eligible, 1);
});

test('new pool login is scoped to one flow and re-reads the saved slot', async () => {
  const f = fixture();
  let added = false;
  f.inspect = async () => ({
    ok: true,
    login: 'missing',
    openai: true,
    mode: 'pool',
    poolReady: added ? 1 : 0,
  });
  f.readBrowserCallback = async (url) => {
    assert.equal(url, 'test-only');
    return 'state-bearing-fixture';
  };
  f.admin = async (endpoint, body) => {
    if (endpoint === 'codex-auth/login') {
      assert.equal(body.device, false);
      assert.equal(body.openBrowser, false);
      assert.ok(!body.reauth && !body.id);
      return { ok: true, url: 'test-only', flowId: 'flow-A' };
    }
    if (endpoint === 'codex-auth/login-status?flowId=flow-A') {
      return added ? { status: 'done', accountId: 'account-B' } : { status: 'pending' };
    }
    if (endpoint === 'codex-auth/login/code') {
      assert.equal(body.flowId, 'flow-A');
      assert.equal(body.input, 'state-bearing-fixture');
      added = true;
      return { ok: true };
    }
    if (endpoint === 'codex-auth/accounts') return { accounts: [eligible('account-B')] };
    assert.fail('unrelated operation attempted');
  };
  const r = await f.browserLogin('pool-login');
  assert.ok(r.ok && r.registered && !r.pending && r.poolReady === 1);
  assert.equal(r.login, 'missing');
  assert.equal(r.accountId, undefined);
});

test('do not confuse an old active account with this new sign-in', async () => {
  const f = fixture();
  f.readBrowserCallback = async () => 'fixture';
  let committed = false;
  f.admin = async (p) => {
    if (p === 'codex-auth/login') return { ok: true, url: 'fixture', flowId: 'flow-B' };
    if (p === 'codex-auth/login/code') {
      committed = true;
      return { ok: true };
    }
    if (p === 'codex-auth/accounts') return { accounts: [eligible('old')] };
    if (p.endsWith('?flowId=flow-B'))
      return committed ? { status: 'done', accountId: 'new' } : { status: 'pending' };
    assert.fail('unrelated operation');
  };
  await assert.rejects(f.addPoolAccount(), /^Error: unconfirmed$/);
});

test('duplicate, cancellation and device-only policy do not force another login', async () => {
  for (const reason of ['cancelled', 'device_only', 'duplicate']) {
    const f = fixture();
    let cancelled = 0,
      wait = 0;
    f.readBrowserCallback = async () => {
      if (reason === 'cancelled') throw new Error('cancelled');
      assert.equal(reason, 'duplicate');
      return 'fixture';
    };
    f.admin = async (p, body) => {
      if (p === 'codex-auth/login')
        return {
          ok: true,
          url: 'fixture',
          flowId: 'flow-C',
          authMethod: reason === 'device_only' ? 'device-only' : undefined,
        };
      if (p === 'codex-auth/login/cancel') {
        assert.equal(body.flowId, 'flow-C');
        cancelled++;
        return { ok: true };
      }
      if (p === 'codex-auth/login/code') return { ok: true };
      if (p.endsWith('?flowId=flow-C'))
        return ++wait === 1
          ? { status: 'pending' }
          : { status: 'error', error: 'account already registered' };
      assert.fail('unrelated operation');
    };
    await assert.rejects(f.addPoolAccount(), (e) => e.message === reason);
    assert.equal(cancelled, reason === 'duplicate' ? 0 : 1);
  }
});

test('explicit pool selection patches exactly one setting on OpenAI', async () => {
  const f = fixture();
  f.process.argv[1] = 'enable-pool';
  let mode = 'direct';
  f.inspect = async () => ({ openai: true, mode });
  f.admin = async (p, data, method) => {
    assert.equal(p, 'providers?name=openai');
    assert.equal(method, 'PATCH');
    assert.deepEqual(Object.keys(data), ['codexAccountMode']);
    assert.equal(data.codexAccountMode, 'pool');
    mode = 'pool';
  };
  assert.equal((await f.run()).mode, 'pool');
  f.process.env.CLIENT_AUTH_MODE = 'forward';
  await assert.rejects(f.run(), /^Error: auth_mode$/);
  await assert.rejects(f.browserLogin('pool-login'), /^Error: auth_mode$/);
});

test('never overwrite a main login or accept a different callback destination', async () => {
  const f = fixture();
  f.inspect = async () => ({ openai: true, mode: 'pool', login: 'signed' });
  await assert.rejects(f.browserLogin('browser-login'), /^Error: main_exists$/);
  for (const h of ['localhost', '127.0.0.1']) {
    const redirect = 'http://' + h + ':1455/auth/callback';
    const matching = redirect + '?state=test-only&code=fixture';
    assert.equal(f.verifyBrowserCallback(matching, 'test-only', redirect), matching);
    for (const invalid of [
      matching + '#x',
      matching.replace(':1455', ':5555'),
      matching.replace(h, 'example.invalid'),
      matching + '&other=1',
      matching + '&code=second',
      matching.replace('test-only', 'other'),
    ]) {
      assert.throws(() => f.verifyBrowserCallback(invalid, 'test-only', redirect));
    }
  }
});

test('Pod CLI uses ordinary browser login and must confirm its own saved login', async () => {
  const { EventEmitter } = require('node:events');
  const { PassThrough } = require('node:stream');
  for (const final of ['signed', 'missing', 'exit-error']) {
    let done = false;
    let child;
    let calls = 0;
    const f = fixture({
      'node:child_process': {
        spawn(bin, argv, opts) {
          assert.ok(bin.endsWith('/codex'));
          assert.equal(argv.length, 1);
          assert.equal(argv[0], 'login');
          assert.equal(opts.env.OPENAI_API_KEY, undefined);
          assert.equal(opts.env.CODEX_API_KEY, undefined);
          assert.equal(opts.env.BROWSER, undefined);
          child = Object.assign(new EventEmitter(), {
            stdout: new PassThrough(),
            stderr: new PassThrough(),
            exitCode: null,
          });
          queueMicrotask(() => {
            child.stderr.write('Browser URL\nhttps://auth.openai.com/oauth/');
            child.stderr.end('authorize?fixture=only\n');
          });
          return child;
        },
      },
      'node:http': {
        get(opts, cb) {
          assert.equal(opts.hostname, '127.0.0.1');
          assert.equal(opts.port, 1455);
          assert.equal(opts.headers.host, '127.0.0.1:1455');
          assert.equal(opts.agent, false);
          assert.equal(opts.headers.authorization, undefined);
          const first = ++calls === 1;
          assert.ok(first ? opts.path.startsWith('/auth/callback?') : opts.path === '/success');
          const res = new EventEmitter();
          res.statusCode = first ? 302 : 200;
          res.headers = first ? { location: '/success' } : {};
          res.resume = () =>
            queueMicrotask(() => {
              res.emit('end');
              if (!first) {
                done = true;
                child.exitCode = final === 'exit-error' ? 1 : 0;
                child.emit('exit', child.exitCode);
              }
            });
          queueMicrotask(() => cb(res));
          return new EventEmitter();
        },
      },
    });
    Object.assign(f.process.env, {
      OPENAI_API_KEY: 'fixture',
      CODEX_API_KEY: 'fixture',
      BROWSER: 'fixture',
    });
    f.inspect = async () => ({
      ok: true,
      openai: true,
      mode: 'pool',
      login: done && final !== 'missing' ? 'signed' : 'missing',
      account: done ? 'recognized' : 'unavailable',
      poolTotal: 3,
    });
    f.readBrowserCallback = async (url) => {
      assert.ok(url.endsWith('fixture=only'));
      return 'http://127.0.0.1:1455/auth/callback?code=fixture&state=fixture';
    };
    if (final === 'signed') {
      const outcome = await f.browserLogin('browser-login');
      assert.ok(outcome.registered && !outcome.pending && outcome.poolTotal === 3);
    } else await assert.rejects(f.browserLogin('browser-login'), /^Error: unconfirmed$/);
    assert.equal(calls, 2);
  }
});

test('CLI refuses external, non-HTTP or unrelated redirects after approval', async () => {
  const { EventEmitter } = require('node:events');
  for (const location of [
    'https://example.invalid/success',
    '//example.invalid/success',
    'http://127.0.0.1:1456/success',
    'file:///success',
    'http://localhost:1455/other',
  ]) {
    let calls = 0;
    const f = fixture({
      'node:http': {
        get(opts, cb) {
          assert.equal(++calls, 1);
          const res = Object.assign(new EventEmitter(), { statusCode: 302, headers: { location } });
          res.resume = () => queueMicrotask(() => res.emit('end'));
          queueMicrotask(() => cb(res));
          return new EventEmitter();
        },
      },
    });
    await assert.rejects(
      f.finishCliCallback('http://localhost:1455/auth/callback?code=fixture'),
      /^Error: exchange$/,
    );
    assert.equal(calls, 1);
  }
});

test('an enforced device-only policy never starts the browser flow', async () => {
  const f = fixture({
    'node:fs': {
      existsSync: () => true,
      readFileSync: () => JSON.stringify({ codexAuthMethod: 'device-only' }),
    },
  });
  f.admin = async () => assert.fail('must not start a flow');
  await assert.rejects(f.addPoolAccount(), /^Error: device_only$/);
});
