// Invoked in the selected Pod only while its public gateway is in maintenance.
// Compare the persisted configuration with OpenCodex's loaded provider list.
// Nothing here invokes model discovery, token refresh or an inference endpoint.
'use strict';
const fs = require('node:fs');
const crypto = require('node:crypto');
const http = require('node:http');

function requireValid(condition) {
  if (!condition) throw new Error('connection check failed');
}
function object(value) {
  return !!value && typeof value === 'object' && !Array.isArray(value);
}
function normalized(v) {
  if (Array.isArray(v)) return v.map(normalized);
  if (!object(v)) return v;
  return Object.fromEntries(
    Object.keys(v)
      .sort()
      .map((k) => [k, normalized(v[k])]),
  );
}
function selected(values) {
  if (values === undefined) return null;
  requireValid(Array.isArray(values));
  return values.map((v) => JSON.stringify(normalized(v))).sort();
}
function keySet(p) {
  // A rotation can change the active key without changing the configured pool.
  const keys = new Set();
  if (p.apiKey) keys.add(p.apiKey);
  if (p.apiKeyPool !== undefined) {
    requireValid(Array.isArray(p.apiKeyPool));
    for (const item of p.apiKeyPool) {
      requireValid(object(item) && typeof item.key === 'string');
      if (item.key) keys.add(item.key);
    }
  }
  return [...keys].sort();
}
function providerSettings(p) {
  const settings = {
    adapter: p.adapter,
    baseUrl: p.baseUrl,
    authMode: p.authMode,
    apiKeyTransport: p.apiKeyTransport,
    private: p.allowPrivateNetwork === true,
    disabled: p.disabled === true,
    live: p.liveModels !== false,
    defaultModel: p.defaultModel,
    codexAccountMode: p.codexAccountMode,
    contextWindow: p.contextWindow,
    modelContextWindows: p.modelContextWindows,
    modelContextTiers: p.modelContextTiers,
    modelPinnedReasoningEfforts: p.modelPinnedReasoningEfforts,
    pinnedReasoningEffort: p.pinnedReasoningEffort,
    modelAutoCompactTokenLimits: p.modelAutoCompactTokenLimits,
  };
  // A live catalog can change during an update. Only pin explicit selections
  // and models configured statically, never transient discovery/health data.
  if (p.liveModels === false) settings.models = selected(p.models);
  return settings;
}
function snapshot(key, config, active, mainLogin, clientFiles = [], slots = {}) {
  requireValid(key.length === 32 && object(config) && object(config.providers) && Array.isArray(active));
  const hmac = (...v) =>
    crypto
      .createHmac('sha256', key)
      .update(JSON.stringify(normalized(v)))
      .digest('hex');
  const running = new Map();
  for (const row of active) {
    requireValid(object(row) && typeof row.name === 'string' && row.name && !running.has(row.name));
    running.set(row.name, row);
  }
  const providers = [];
  for (const [name, p] of Object.entries(config.providers)) {
    const loaded = running.get(name);
    requireValid(
      object(p) && loaded && typeof loaded.adapter === 'string' && typeof loaded.baseUrl === 'string',
    );
    const keys = keySet(p);
    requireValid(!keys.length || loaded.hasApiKey === true);
    requireValid(!p.headers || !Object.keys(p.headers).length || loaded.hasHeaders === true);
    const privateSettings = {
      keys,
      headers: p.headers,
      optional: p.keyOptional === true,
      selected: selected(p.selectedModels),
      excluded: selected(p.disabledModels),
      aliases: p.modelAliases,
      proxy: p.proxy,
      noProxy: p.noProxy,
    };
    providers.push(
      hmac(
        'provider',
        name,
        providerSettings(p),
        privateSettings,
        providerSettings(loaded),
        loaded.hasApiKey === true,
        loaded.hasHeaders === true,
      ),
    );
  }
  requireValid(providers.length > 0 && providers.length <= 2048);
  const accounts = config.codexAccounts ?? [];
  requireValid(Array.isArray(accounts) && accounts.length <= 4096);
  const ids = accounts.map((a) => {
    requireValid(object(a) && typeof a.id === 'string' && a.id);
    // A refresh legitimately replaces the grant. Anchor its slot to the
    // account, not to short-lived token bytes, generations or quota data.
    const entry = Object.hasOwn(slots, a.id) ? slots[a.id] : undefined;
    const credential = entry?.deletedAt == null ? (entry?.credential ?? entry) : undefined;
    const linked =
      credential &&
      typeof credential.chatgptAccountId === 'string' &&
      typeof credential.accessToken === 'string' &&
      typeof credential.refreshToken === 'string';
    return hmac('account', a.id, linked ? credential.chatgptAccountId : null);
  });
  return {
    version: 1,
    providers: providers.sort(),
    accounts: ids.sort(),
    main: mainLogin,
    clients: clientFiles.map(([path, data]) => hmac('client', path, data)).sort(),
    shared: Object.keys(config.providers).some(name =>
      /^(?:caveman-local(?:-[a-z0-9-]+)?|cvm-[a-f0-9]{9})$/.test(name)),
    settings: hmac(
      'routing',
      config.defaultProvider ?? 'openai',
      selected(config.disabledModels),
      config.customModels,
      config.proxy,
      config.noProxy,
    ),
  };
}

function credentialSlots(config) {
  const path = '/state/opencodex/codex-accounts.json';
  if (!config.codexAccounts?.length || !fs.existsSync(path)) return {};
  const meta = fs.lstatSync(path);
  requireValid(meta.isFile() && meta.size <= 32 * 1024 * 1024);
  const records = JSON.parse(fs.readFileSync(path, 'utf8'));
  requireValid(object(records));
  return records;
}

function clientSettings() {
  const files = [];
  const pref = '/state/catalog/preferences';
  const paths = ['/state/codex/config.toml', '/state/catalog/remote-pcs-v1.json'];
  if (fs.existsSync(pref)) {
    requireValid(fs.lstatSync(pref).isDirectory());
    for (const name of fs.readdirSync(pref)) {
      if (/^[a-f0-9]{64}\.json$/.test(name)) paths.push(pref + '/' + name);
    }
  }
  for (const path of paths) {
    if (!fs.existsSync(path)) continue;
    const meta = fs.lstatSync(path);
    requireValid(meta.isFile() && meta.size <= 8 * 1024 * 1024);
    const data = fs.readFileSync(path, 'utf8');
    files.push([path, path.endsWith('.json') ? JSON.parse(data) : data]);
  }
  return files;
}

function loadedProviders() {
  // Local management is available even if the optional web port is disabled.
  // Never send the admin credential anywhere other than this fixed loopback.
  const token = fs.readFileSync('/run/secrets/admin-key', 'utf8').trim();
  requireValid(token.length >= 32);
  return new Promise((resolve, reject) => {
    const req = http.get(
      {
        hostname: '127.0.0.1',
        port: 10100,
        path: '/api/providers',
        agent: false,
        headers: {
          authorization: 'Bearer ' + token,
          accept: 'application/json',
          'accept-encoding': 'identity',
        },
        signal: AbortSignal.timeout(8000),
      },
      (res) => {
        if (res.statusCode !== 200) {
          res.destroy();
          reject(new Error('unavailable'));
          return;
        }
        const chunks = [];
        let size = 0;
        res.on('error', reject);
        res.on('data', (chunk) => {
          size += chunk.length;
          if (size > 8 * 1024 * 1024) res.destroy(new Error('oversize'));
          else chunks.push(chunk);
        });
        res.on('end', () => {
          try {
            resolve(JSON.parse(Buffer.concat(chunks).toString('utf8')));
          } catch {
            reject(new Error('invalid'));
          }
        });
      },
    );
    req.once('error', reject);
  });
}
async function run() {
  const key = fs.readFileSync(0);
  try {
    requireValid(key.length === 32);
    const path = '/state/opencodex/config.json';
    const stat = fs.lstatSync(path);
    requireValid(stat.isFile() && stat.size > 0 && stat.size <= 16 * 1024 * 1024);
    const config = JSON.parse(fs.readFileSync(path, 'utf8'));
    const active = await loadedProviders();
    const mainPath = '/state/codex/auth.json';
    const meta = fs.existsSync(mainPath) ? fs.lstatSync(mainPath) : null;
    const main = !!meta && meta.isFile() && meta.size > 0;
    return snapshot(key, config, active, main, clientSettings(), credentialSlots(config));
  } finally {
    key.fill(0);
  }
}
run()
  .then((data) => process.stdout.write(JSON.stringify(data)))
  .catch(() => {
    process.exitCode = 1;
  });
