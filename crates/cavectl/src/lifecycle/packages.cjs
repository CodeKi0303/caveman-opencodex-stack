// Embedded by cavectl. Check runs in a disposable container. Only a build
// layer may install, using the exact versions returned by that check.
'use strict';
const fs = require('node:fs');
const { execFileSync } = require('node:child_process');

const names = {
  opencodex: '@bitkyc08/opencodex',
  caveman: '@caveman-ai/cli',
  codex: '@openai/codex',
  bun: 'bun',
};
const entries = Object.entries(names);
const read = path => JSON.parse(fs.readFileSync(path, 'utf8'));
const env = { ...process.env };
class Problem extends Error {}
function ensure(condition, code) {
  if (!condition) throw new Problem(code);
}
function exact(version) {
  ensure(typeof version === 'string' && /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version)
    && version.split('.').every(n => Number.isSafeInteger(Number(n))), 'invalid_version');
  return version;
}
function installed() {
  return Object.fromEntries(entries.map(([key, name]) => {
    const pkg = read('node_modules/' + name + '/package.json');
    ensure(pkg.name === name, 'invalid_package');
    return [key, exact(pkg.version)];
  }));
}
function invoke(file, args, timeout) {
  return execFileSync(file, args, {
    env, timeout, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'],
  }).trim();
}
function npm(args) {
  // The platform-specific Codex and Bun archives are much larger than
  // metadata. Allow slow proxy downloads without stretching a routine check.
  const check = args[0] === 'view';
  return invoke('npm', [...args, '--prefer-online', '--fetch-retries=1',
    check ? '--fetch-timeout=30000' : '--fetch-timeout=90000',
    '--no-audit', '--no-fund'], check ? 90000 : 600000);
}
function resolve() {
  const view = (name, ...extra) => JSON.parse(npm(['view', name + '@latest',
    'version', ...extra, '--json']));
  // Query both fields together so a concurrent release cannot mix the
  // OpenCodex code and the exact Bun runtime it requires.
  const ocx = view(names.opencodex, 'dependencies.bun');
  return {
    opencodex: exact(ocx.version),
    bun: exact(ocx['dependencies.bun']),
    caveman: exact(view(names.caveman)),
    codex: exact(view(names.codex)),
  };
}
function changed(current, target) {
  ensure(target && typeof target === 'object' && Object.keys(target).length === entries.length,
    'invalid_target');
  let update = false;
  for (const [key] of entries) {
    const from = current[key].split('.').map(Number);
    const to = exact(target[key]).split('.').map(Number);
    const diff = to.findIndex((part, i) => part !== from[i]);
    if (diff === -1) continue;
    ensure(to[diff] > from[diff], 'downgrade');
    update = true;
  }
  return update;
}
function checkCompanions() {
  for (const bin of ['caveman-proxy', 'caveman-mcp']) {
    fs.accessSync('/opt/caveman/bin/' + bin, fs.constants.X_OK);
  }
}
function install(current, target) {
  ensure(process.cwd() === '/app' && !fs.existsSync('/run/secrets/admin-key'), 'build_only');
  // The private env file is mounted as a Podman build secret, never sourced.
  for (const line of fs.readFileSync('/run/secrets/runtime_proxy', 'utf8').split('\n')) {
    if (!line) continue;
    const match = /^(HTTP_PROXY|HTTPS_PROXY|NO_PROXY|http_proxy|https_proxy|no_proxy)=([^\0\r]*)$/.exec(line);
    ensure(match, 'invalid_proxy');
    env[match[1]] = match[2];
  }
  const pkg = read('package.json');
  ensure(pkg.name === 'caveman-stack-runtime' && Object.keys(pkg.dependencies).length === entries.length,
    'invalid_package');
  for (const [key, name] of entries) {
    ensure(Object.hasOwn(pkg.dependencies, name), 'invalid_package');
    pkg.dependencies[name] = target[key];
  }
  pkg.overrides = { [names.opencodex]: { bun: '$bun' } };
  fs.writeFileSync('package.json', JSON.stringify(pkg, null, 2) + '\n');
  // A populated node_modules can cause npm to omit other platforms' optional
  // binaries from the lock. Retain the existing lock for unchanged packages.
  fs.rmSync('node_modules', { recursive: true, force: true });
  npm(['install', '--package-lock-only', '--ignore-scripts', '--include=optional']);
  const lock = read('package-lock.json').packages;
  for (const [key, name] of entries) {
    ensure(lock[''].dependencies[name] === target[key] &&
      lock['node_modules/' + name]?.version === target[key], 'lock_mismatch');
  }
  ensure(lock['node_modules/' + names.opencodex].dependencies.bun === target.bun, 'lock_mismatch');
  npm(['ci', '--omit=dev', '--include=optional', '--ignore-scripts']);
  npm(['rebuild', 'bun']);
  ensure(!changed(installed(), target), 'install_mismatch');
  ensure(invoke('node_modules/.bin/bun', ['--version'], 15000) === target.bun, 'bun_mismatch');
  ensure(invoke(process.execPath, ['node_modules/@openai/codex/bin/codex.js', '--version'], 15000)
    === 'codex-cli ' + target.codex, 'codex_mismatch');
  // The immutable base already contains the binaries verified by this CLI.
  // A Codex-only upgrade should not require access to GitHub Releases.
  if (current.caveman === target.caveman) {
    try {
      checkCompanions();
      return;
    } catch (error) {
      if (!['ENOENT', 'EACCES'].includes(error.code)) throw error;
    }
  }
  env.CAVEMAN_HOME = '/opt/caveman';
  env.NODE_USE_ENV_PROXY = '1';
  env.CAVEMAN_TELEMETRY = '0';
  delete env.CAVEMAN_OFFLINE;
  fs.rmSync('/opt/caveman/bin', { recursive: true, force: true });
  invoke(process.execPath, ['node_modules/@caveman-ai/cli/dist/index.js', 'setup', '--install'], 300000);
  checkCompanions();
}
function run() {
  const args = process.argv.slice(__filename === '[eval]' ? 1 : 2);
  const [mode, target] = args;
  ensure((mode === 'check' && args.length === 1) ||
    (mode === 'install' && args.length === 2), 'invalid_operation');
  const current = installed();
  const tmp = fs.mkdtempSync(require('node:os').tmpdir() + '/caveman-update-');
  try {
    // Neither npm logs nor its credential-bearing cache belong in an image.
    env.HOME = tmp;
    env.CODEX_HOME = tmp + '/codex';
    env.npm_config_cache = tmp + '/npm';
    const latest = mode === 'check' ? resolve() : JSON.parse(target);
    const update = changed(current, latest);
    if (mode === 'install') install(current, latest);
    return { ok: true, changed: update, current, latest };
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
try {
  console.log(JSON.stringify(run()));
} catch (error) {
  // npm diagnostics and errors from child processes may contain proxy secrets.
  console.log(JSON.stringify({ ok: false, error: error instanceof Problem ? error.message : 'package_error' }));
  process.exitCode = 1;
}
