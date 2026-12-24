// Exercise the exact embedded program with no registry, container or secrets.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const source = fs.readFileSync(path.join(__dirname, '../../crates/cavectl/src/lifecycle/packages.cjs'), 'utf8');
const base = require('../../packaging/server/package.json');
const names = { opencodex: '@bitkyc08/opencodex', caveman: '@caveman-ai/cli', codex: '@openai/codex', bun: 'bun' };
const current = { opencodex: '2.100.9', caveman: '5.1.0', codex: '0.177.3', bun: '1.4.4' };
const latest = { ...current, opencodex: '2.100.10', codex: '0.180.0', bun: '1.5.0' };
const proxy = 'http://fixture:secret@proxy.invalid';

function run(opts = {}) {
  const calls = [], removed = [], verified = [], output = [];
  const disk = {
    'package.json': JSON.stringify(base),
    '/run/secrets/runtime_proxy': opts.proxy ?? 'HTTPS_PROXY=' + proxy + '\nhttps_proxy=' + proxy + '\n',
  };
  const modules = versions => {
    for (const [key, name] of Object.entries(names)) {
      disk['node_modules/' + name + '/package.json'] = JSON.stringify({ name, version: versions[key] });
    }
  };
  modules(opts.installed ?? current);
  const io = {
    readFileSync: p => disk[p],
    writeFileSync: (p, s) => { disk[p] = s; },
    mkdtempSync: () => '/tmp/test-cache',
    rmSync: p => removed.push(p),
    existsSync: p => opts.running && p === '/run/secrets/admin-key',
    accessSync(p) {
      if (opts.missing && !removed.includes('/opt/caveman/bin')) {
        throw Object.assign(new Error(), { code: 'ENOENT' });
      }
      verified.push(p);
    },
    constants: fs.constants,
  };
  function execFileSync(file, args, options) {
    calls.push({ file, args: [...args], env: { ...options.env }, removed: [...removed] });
    if (opts.fail === args[0]) throw new Error('raw diagnostic ' + proxy);
    if (args[0] === 'view') {
      const versions = opts.registry ?? latest;
      const key = Object.keys(names).find(k => names[k] + '@latest' === args[1]);
      return JSON.stringify(key === 'opencodex' ?
        { version: versions[key], 'dependencies.bun': versions.bun } : versions[key]);
    }
    if (args[0] === 'install') {
      const { dependencies } = JSON.parse(disk['package.json']);
      const packages = { '': { dependencies } };
      for (const [name, version] of Object.entries(dependencies)) packages['node_modules/' + name] = { version };
      packages['node_modules/' + names.opencodex].dependencies = { bun: dependencies.bun };
      if (opts.badLock) packages['node_modules/bun'].version = '1.0.0';
      disk['package-lock.json'] = JSON.stringify({ packages });
    }
    if (args[0] === 'ci') modules(latest);
    if (file.endsWith('/bun')) return latest.bun;
    if (args[0].endsWith('codex.js')) return 'codex-cli ' + (opts.binary ?? latest.codex);
    return '';
  }
  const script = '/run/secrets/package_tool';
  const proc = {
    env: { CAVEMAN_OFFLINE: '1', NODE_EXTRA_CA_CERTS: '/run/secrets/ca' },
    execPath: '/usr/local/bin/node',
    cwd: () => '/app',
    argv: opts.install ? ['node', script, 'install', JSON.stringify(opts.install)] : ['node', 'check'],
  };
  const builtins = { 'node:fs': io, 'node:os': require('node:os'), 'node:child_process': { execFileSync } };
  vm.runInNewContext(source, {
    __filename: opts.install ? script : '[eval]',
    require: name => builtins[name], process: proc, console: { log: value => output.push(value) },
  });
  assert.equal(output.length, 1);
  assert.ok(!output[0].includes('secret'));
  const result = JSON.parse(output[0]);
  assert.equal(proc.exitCode, result.ok ? undefined : 1);
  assert.equal(removed.at(-1), '/tmp/test-cache');
  return { result, calls, disk, removed, verified };
}

test('check compares installed packages, queries stable tags and takes Bun from OpenCodex without writing the image', () => {
  const { result, calls, disk, removed } = run();
  assert.deepEqual(result, { ok: true, changed: true, current, latest });
  assert.deepEqual(calls.map(c => c.args[1]), [names.opencodex, names.caveman, names.codex].map(n => n + '@latest'));
  assert.ok(calls[0].args.includes('dependencies.bun'));
  assert.ok(calls.every(c => c.args[0] === 'view' && c.args.includes('--prefer-online')));
  assert.equal(disk['package.json'], JSON.stringify(base));
  assert.deepEqual(removed, ['/tmp/test-cache']);
  assert.deepEqual(run({ installed: latest }).result, { ok: true, changed: false, current: latest, latest });
});

test('check fails closed for prereleases, ranges, downgrades and unavailable registry', () => {
  for (const change of [{ codex: '1.0.0-beta.1' }, { bun: '^1.5.0' }, { opencodex: '2.01.0' },
    { bun: undefined }, { caveman: '5.0.9' }]) {
    assert.equal(run({ registry: { ...latest, ...change } }).result.ok, false);
  }
  assert.equal(run({ fail: 'view' }).result.ok, false);
});

test('install locks the checked versions once and replaces stale binaries in the candidate only', () => {
  const installed = { ...current, caveman: '5.0.0' };
  const { result, calls, disk, verified } = run({ install: latest, installed });
  assert.deepEqual(result, { ok: true, changed: true, current: installed, latest });
  const pkg = JSON.parse(disk['package.json']);
  for (const [key, name] of Object.entries(names)) assert.equal(pkg.dependencies[name], latest[key]);
  assert.equal(pkg.overrides[names.opencodex].bun, '$bun');
  assert.deepEqual(calls.filter(c => c.file === 'npm').map(c => c.args[0]), ['install', 'ci', 'rebuild']);
  assert.ok(calls[0].removed.includes('node_modules'));
  assert.ok(calls[0].args.includes('--package-lock-only'));
  assert.ok(calls[1].args.includes('--include=optional'));
  const setup = calls.at(-1);
  assert.ok(setup.removed.includes('/opt/caveman/bin'));
  assert.deepEqual(setup.args.slice(1), ['setup', '--install']);
  assert.equal(setup.env.CAVEMAN_OFFLINE, undefined);
  assert.equal(setup.env.CAVEMAN_HOME, '/opt/caveman');
  assert.ok(calls.every(c => c.env.HTTPS_PROXY === proxy && c.env.NODE_EXTRA_CA_CERTS === '/run/secrets/ca'));
  assert.deepEqual(verified, ['/opt/caveman/bin/caveman-proxy', '/opt/caveman/bin/caveman-mcp']);
});

test('an unchanged Caveman CLI reuses executable companions and repairs missing binaries', () => {
  const { result, calls, removed, verified } = run({ install: latest });
  assert.equal(result.ok, true);
  assert.deepEqual(verified, ['/opt/caveman/bin/caveman-proxy', '/opt/caveman/bin/caveman-mcp']);
  assert.ok(!removed.includes('/opt/caveman/bin'));
  assert.ok(!calls.some(c => c.args.includes('--install')));
  const repair = run({ install: latest, missing: true });
  assert.equal(repair.result.ok, true);
  assert.ok(repair.calls.at(-1).args.includes('--install'));
});

test('install rejects invalid targets, secret injection, live Pod writes and inconsistent artifacts', () => {
  for (const opts of [{ install: { ...latest, other: '1.0.0' } }, { install: { ...latest, bun: '1.0.0' } },
    { proxy: 'NODE_OPTIONS=malicious' }, { running: true }]) {
    const { result, calls, removed } = run({ install: latest, ...opts });
    assert.equal(result.ok, false);
    assert.deepEqual(calls, []);
    assert.deepEqual(removed, ['/tmp/test-cache']);
  }
  const lock = run({ install: latest, badLock: true });
  assert.equal(lock.result.error, 'lock_mismatch');
  assert.equal(lock.calls.length, 1);
  assert.equal(run({ install: latest, binary: '0.1.0' }).result.error, 'codex_mismatch');
  assert.equal(run({ install: latest, fail: 'ci' }).result.ok, false);
});
