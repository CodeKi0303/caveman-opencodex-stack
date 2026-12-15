// Concatenated with pod_tools.cjs in cavectl. The desktop gets only the
// public authorization request and a projected result over a private pipe.
// The verifier, token exchange and credential persistence stay in the Pod.

function verifyBrowserRequest(raw) {
  requireThat(
    typeof raw === 'string' &&
      raw.length <= 8192 &&
      /^https:\/\/auth\.openai\.com\/oauth\/authorize\?[!-~]+$/.test(raw),
    'login_url',
  );
  const uri = new URL(raw);
  const one = (key) => {
    const values = uri.searchParams.getAll(key);
    requireThat(values.length === 1 && values[0], 'login_url');
    return values[0];
  };
  requireThat(
    !uri.hash &&
      !uri.username &&
      !uri.password &&
      uri.origin === 'https://auth.openai.com' &&
      uri.pathname === '/oauth/authorize' &&
      one('response_type') === 'code' &&
      one('code_challenge_method') === 'S256' &&
      /^[A-Za-z0-9_-]{43}$/.test(one('code_challenge')) &&
      ['http://localhost:1455/auth/callback', 'http://127.0.0.1:1455/auth/callback'].includes(
        one('redirect_uri'),
      ) &&
      /^[a-zA-Z0-9._~-]{16,256}$/.test(one('state')),
    'login_url',
  );
  // Pin the public Codex OAuth client ID used by the bundled CLI and OpenCodex.
  const hash = require('node:crypto').createHash('sha256').update(one('client_id')).digest('hex');
  requireThat(hash === '584341c2f0e88ad1f7c6856553d81dc4776ff42c43951daed3e2d8d91552eaa2', 'login_url');
  for (const name of [
    'access_token',
    'refresh_token',
    'id_token',
    'code',
    'code_verifier',
    'client_secret',
  ])
    requireThat(!uri.searchParams.has(name), 'login_url');
  return one('state');
}
function verifyBrowserCallback(line, state, redirect) {
  requireThat(
    typeof line === 'string' &&
      line.length <= 4096 &&
      /^http:\/\/(?:localhost|127\.0\.0\.1):1455\/auth\/callback\?[!-~]+$/.test(line) &&
      line.startsWith(redirect + '?'),
    'callback',
  );
  const uri = new URL(line);
  const qs = uri.searchParams;
  requireThat(
    !uri.hash &&
      !uri.username &&
      !uri.password &&
      !qs.has('error') &&
      qs.getAll('state').length === 1 &&
      qs.get('state') === state &&
      qs.getAll('code').length === 1 &&
      /^[!-~]{1,3072}$/.test(qs.get('code')) &&
      [...qs.keys()].every((key) => key === 'code' || key === 'state'),
    'callback',
  );
  return line;
}
async function readBrowserCallback(url) {
  const state = verifyBrowserRequest(url);
  const line = await new Promise((resolve, reject) => {
    let data = '';
    const timer = setTimeout(() => stop('expired'), 245000);
    function stop(reason) {
      clearTimeout(timer);
      process.stdin.removeListener('data', readChunk);
      process.stdin.removeListener('end', eof);
      process.stdin.removeListener('error', eof);
      process.stdin.pause();
      process.stdout.removeListener('error', eof);
      if (reason) reject(new Problem(reason));
      else resolve(data.split('\n', 1)[0].replace(/\r$/, ''));
    }
    function eof() {
      stop('cancelled');
    }
    function readChunk(chunk) {
      data += chunk;
      if (data.length > 4098) stop('callback');
      else if (data.includes('\n')) stop();
    }
    process.stdin.setEncoding('utf8');
    process.stdin.once('end', eof);
    process.stdin.once('error', eof);
    process.stdin.on('data', readChunk);
    process.stdout.once('error', eof);
    process.stdout.write(JSON.stringify({ step: 'authorize', url }) + '\n');
  });
  if (line === 'cancel') throw new Problem('cancelled');
  return verifyBrowserCallback(line, state, new URL(url).searchParams.get('redirect_uri'));
}

function browserPolicyDisabled() {
  const file = '/state/opencodex/config.json';
  if (!fs.existsSync(file)) return false;
  try {
    return JSON.parse(read(file)).codexAuthMethod === 'device-only';
  } catch {
    throw new Problem('opencodex');
  }
}
async function addPoolAccount() {
  requireThat(!browserPolicyDisabled(), 'device_only');
  const grant = await admin('codex-auth/login', { openBrowser: false, device: false });
  requireThat(
    grant?.ok && typeof grant.flowId === 'string' && /^[a-zA-Z0-9_-]{1,160}$/.test(grant.flowId),
    'login_start',
  );
  const flowId = grant.flowId;
  let terminal = false;
  try {
    requireThat(!grant.deviceCode && grant.authMethod !== 'device-only', 'device_only');
    const input = await readBrowserCallback(grant.url);
    // Submit the full, state-bearing redirect to this exact pending flow.
    // Do not accept raw codes or query the provider's "latest" login.
    const statusPath = 'codex-auth/login-status?flowId=' + encodeURIComponent(flowId);
    const waiting = await admin(statusPath);
    requireThat(waiting.status === 'pending', 'expired');
    const accepted = await admin('codex-auth/login/code', { flowId, input });
    requireThat(accepted.ok === true, 'callback');
    const until = Date.now() + 65000;
    while (Date.now() < until) {
      const result = await admin(statusPath);
      if (result.status === 'done') {
        terminal = true;
        requireThat(typeof result.accountId === 'string' && result.accountId.length > 0, 'unconfirmed');
        const rows = await admin('codex-auth/accounts').catch(() => null);
        const saved = rows?.accounts?.find(
          (a) => a.id === result.accountId && a.isMain === false && a.slotKind === 'pool',
        );
        requireThat(saved?.hasCredential, 'unconfirmed');
        return { pending: result.validationPending === true || !usableAccount(saved) };
      }
      if (result.status === 'error') {
        terminal = true;
        if (/already|duplicate|collision|same account/i.test(String(result.error)))
          throw new Problem('duplicate');
        if (result.code === 'codex_warmup_rate_limited') throw new Problem('limited');
        if (result.code === 'codex_warmup_failed') throw new Problem('warmup');
        throw new Problem('exchange');
      }
      requireThat(result.status === 'pending', 'expired');
      await new Promise((resolve) => setTimeout(resolve, 900));
    }
    throw new Problem('unconfirmed');
  } finally {
    if (!terminal) await admin('codex-auth/login/cancel', { flowId }).catch(() => {});
  }
}

function cliBrowserRequest(child) {
  return new Promise((resolve, reject) => {
    let size = 0;
    const timer = setTimeout(() => fail('login_start'), 20000);
    function fail(reason) {
      clearTimeout(timer);
      reject(new Problem(reason));
    }
    child.once('error', () => fail('login_start'));
    child.once('exit', () => fail('login_start'));
    for (const stream of [child.stdout, child.stderr]) {
      let text = '';
      stream.setEncoding('utf8');
      stream.on('error', () => fail('login_start'));
      stream.on('data', (chunk) => {
        size += chunk.length;
        if (size > 32768) {
          fail('login_start');
          return;
        }
        text += chunk || '';
        const clean = text.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, '');
        const match = clean.match(/https:\/\/auth\.openai\.com\/oauth\/authorize\?[^\s\x1b]+(?=[\s\x1b])/);
        if (match) {
          clearTimeout(timer);
          resolve(match[0]);
        }
      });
    }
  });
}
// CLI releases use either 127.0.0.1 or localhost as the registered host.
// Always connect to the numeric loopback; only the same local success page
// may follow the callback. Its query may contain private data. Do not log it.
async function finishCliCallback(value) {
  const http = require('node:http');
  const start = new URL(value);
  const hosts = ['127.0.0.1:1455', 'localhost:1455'];
  const local = (u) =>
    u.protocol === 'http:' && hosts.includes(u.host) && !u.username && !u.password && !u.hash;
  requireThat(local(start) && start.pathname === '/auth/callback', 'callback');
  const get = (u) =>
    new Promise((resolve, reject) => {
      const req = http.get(
        {
          hostname: '127.0.0.1',
          port: 1455,
          path: u.pathname + u.search,
          headers: { host: u.host, connection: 'close' },
          agent: false,
          signal: AbortSignal.timeout(45000),
        },
        (res) => {
          const status = res.statusCode;
          const location = res.headers.location;
          res.once('error', reject);
          res.once('end', () => resolve({ status, location }));
          res.resume();
        },
      );
      req.once('error', reject);
    });
  let reply = await get(start);
  if ([301, 302, 303, 307, 308].includes(reply.status)) {
    requireThat(typeof reply.location === 'string' && reply.location.length < 16384, 'exchange');
    const success = new URL(reply.location, start);
    requireThat(local(success) && success.pathname === '/success', 'exchange');
    reply = await get(success);
  }
  requireThat(reply.status >= 200 && reply.status < 300, 'exchange');
}

async function loginMain() {
  // Normal CLI OAuth, with no --device-auth and no auth.json import.
  const env = { ...process.env, NO_COLOR: '1', RUST_LOG: 'off', OTEL_SDK_DISABLED: 'true' };
  delete env.OPENAI_API_KEY;
  delete env.CODEX_API_KEY;
  delete env.BROWSER;
  const child = require('node:child_process').spawn(codex, ['login'], {
    detached: true,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const done = new Promise((resolve) => {
    child.once('exit', (code) => resolve(code));
    child.once('error', () => resolve(-1));
  });
  try {
    const url = await cliBrowserRequest(child);
    const callback = await readBrowserCallback(url);
    requireThat(child.exitCode === null && !child.signalCode, 'expired');
    await finishCliCallback(callback);
    let timer;
    try {
      const code = await Promise.race([
        done,
        new Promise((resolve) => {
          timer = setTimeout(() => resolve(-1), 10000);
        }),
      ]);
      requireThat(code === 0, 'unconfirmed');
    } finally {
      clearTimeout(timer);
    }
    return { pending: false };
  } finally {
    // Stop only our own unfinished detached CLI process group.
    if (child.pid && child.exitCode === null && !child.signalCode) {
      try {
        process.kill(-child.pid, 'SIGTERM');
      } catch {}
      const timer = setTimeout(() => {
        if (child.exitCode === null && !child.signalCode)
          try {
            process.kill(-child.pid, 'SIGKILL');
          } catch {}
      }, 1500);
      await done;
      clearTimeout(timer);
    }
  }
}
async function browserLogin(task) {
  requireThat(process.env.CLIENT_AUTH_MODE === 'server', 'auth_mode');
  const before = await inspect();
  requireThat(before.openai && before.mode === 'pool', 'auth_mode');
  const isMain = task === 'browser-login';
  if (isMain) requireThat(before.login === 'missing', 'main_exists');
  const result = isMain ? await loginMain() : await addPoolAccount();
  const current = await inspect();
  requireThat(current.openai && current.mode === 'pool', 'unconfirmed');
  if (isMain) requireThat(current.login === 'signed', 'unconfirmed');
  return {
    ...current,
    registered: true,
    pending: result.pending || (isMain ? current.account !== 'recognized' : current.poolReady === 0),
  };
}
