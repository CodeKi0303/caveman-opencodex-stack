// Included in cavectl. Run only by the owning SSH login inside the selected
// container. No API listener, credentials in argv, or raw upstream diagnostics.
'use strict';
const fs = require('node:fs');
const { spawnSync } = require('node:child_process');
const net = require('node:net');
const dns = require('node:dns').promises;
const { URL } = require('node:url');
const localName = 'caveman-local';
function localProvider(name) {
  return typeof name === 'string' &&
    /^(?:caveman-local(?:-[a-z0-9-]+)?|cvm-[a-f0-9]{9})$/.test(name);
}
const codex = '/app/node_modules/.bin/codex';
class Problem extends Error {}
function requireThat(value, code) {
  if (!value) throw new Problem(code);
}
function read(path) { return fs.readFileSync(path, 'utf8').trim(); }
function admin(path, body, method) {
  const url = new URL('http://127.0.0.1:10100/api/' + path);
  return request(url, read('/run/secrets/admin-key'), body, null, 15000, method);
}
async function request(url, token, data, address, timeout, method) {
  const secure = url.protocol === 'https:';
  const http = require(secure ? 'node:https' : 'node:http');
  // Use a one-shot direct connection to the checked address. Never follow
  // redirects, inherit proxy credentials, or forward device identity headers.
  const headers = { accept: 'application/json', 'accept-encoding': 'identity' };
  if (token) headers.authorization = 'Bearer ' + token;
  if (data) headers['content-type'] = 'application/json';
  const options = { agent: false, method: method || (data ? 'POST' : 'GET'), headers,
    signal: AbortSignal.timeout(timeout), maxHeaderSize: 32768 };
  if (secure && fs.existsSync('/state/company-ca-bundle.pem'))
    options.ca = fs.readFileSync('/state/company-ca-bundle.pem');
  if (address) {
    options.family = address.family;
    options.lookup = (_host, _opts, cb) => cb(null, address.address, address.family);
  }
  return new Promise((resolve, reject) => {
    const req = http.request(url, options, res => {
      const status = res.statusCode;
      if (status < 200 || status >= 300) {
        res.destroy();
        reject(new Problem(!address ? (status === 409 ? 'login_busy' : 'opencodex') :
          status === 401 || status === 403 ? 'denied' :
          status === 404 ? 'models_path' : status < 400 ? 'redirect' : 'upstream'));
        return;
      }
      let size = 0;
      const chunks = [];
      res.on('error', reject);
      res.on('data', chunk => {
        size += chunk.length;
        if (size > 4194304) res.destroy(new Problem('too_large'));
        else chunks.push(chunk);
      });
      res.on('end', () => {
        try { resolve(JSON.parse(Buffer.concat(chunks).toString('utf8'))); }
        catch { reject(new Problem(address ? 'catalog' : 'opencodex')); }
      });
    });
    req.on('error', reject);
    req.end(data ? JSON.stringify(data) : undefined);
  });
}

const privateRanges = new net.BlockList();
const excluded = new net.BlockList();
for (const [ip, bits] of [['10.0.0.0',8],['172.16.0.0',12],['192.168.0.0',16],['100.64.0.0',10]])
  privateRanges.addSubnet(ip, bits);
privateRanges.addSubnet('fc00::',7,'ipv6');
for (const [ip,bits] of [['127.0.0.0',8],['169.254.0.0',16],['0.0.0.0',8],['224.0.0.0',3]])
  excluded.addSubnet(ip,bits);
// A mapped /96 rule in a Node BlockList would also exclude *every* IPv4 host.
for (const [ip,bits] of [['::',96],['fe80::',10],['ff00::',8]])
  excluded.addSubnet(ip,bits,'ipv6');

async function destination(input) {
  const value = input.base_url;
  requireThat(typeof value === 'string' && value.length <= 512 &&
    /^https?:\/\/[A-Za-z0-9.:\[\]-]+(?:\/[A-Za-z0-9_.~-]+)*\/v1\/?$/.test(value) &&
    !value.includes('..') && !value.includes('/./'), 'address');
  let url;
  try { url = new URL(value); } catch { throw new Problem('address'); }
  const hostname = url.hostname.replace(/^\[|\]$/g, '');
  requireThat(hostname && !url.username && !url.password && !url.hash && !url.search &&
    !/(^|\.)(localhost|metadata\.google\.internal)\.?$/i.test(hostname) &&
    url.port !== '0', 'address');
  const addresses = await dns.lookup(hostname, {all:true, verbatim:true});
  requireThat(addresses.length && addresses.every(a =>
    !/^::ffff:/i.test(a.address) && !excluded.check(a.address, 'ipv'+a.family)), 'address');
  const isPrivate = a => privateRanges.check(a.address, 'ipv'+a.family);
  requireThat(addresses.every(isPrivate) || addresses.every(a => !isPrivate(a)), 'address');
  const privateNetwork = isPrivate(addresses[0]);
  requireThat(url.protocol === 'https:' || (privateNetwork && input.allow_http === true), 'https');
  if (privateNetwork && (process.env.HTTPS_PROXY || process.env.HTTP_PROXY ||
      process.env.https_proxy || process.env.http_proxy)) {
    const exceptions = (process.env.NO_PROXY || process.env.no_proxy || '').split(',')
      .map(s => s.trim().toLowerCase());
    requireThat(exceptions.includes(hostname.toLowerCase()) || exceptions.includes('*'),'proxy');
  }
  url.pathname = url.pathname.replace(/\/$/, '');
  return {url, privateNetwork, address: addresses.find(a => a.family === 4) || addresses[0]};
}
function validModel(name) {
  return typeof name === 'string' && /^[A-Za-z0-9][A-Za-z0-9._:+/-]*$/.test(name)
    && !name.includes('..') && !name.includes('//') && !name.endsWith('/')
    && name.length + localName.length + 1 <= 128;
}
async function providers() {
  const rows = await admin('providers');
  requireThat(Array.isArray(rows),'opencodex');
  return rows;
}
// Only the routing namespace is normalized. Preserve the exact upstream ID,
// including mixed case, a vendor path, and optional tags after a colon.
function providerName(rows, endpoint, adapter, selected, chosen) {
  const limit = Math.min(64, 127 - Math.max(...chosen.map(id => id.length)));
  const label = selected.toLowerCase().replace(/[^a-z0-9]+/g, '-');
  const stem = selected ? localName + '-' + label : localName;
  const used = new Set(rows.map(p => p.name.toLowerCase()));
  const name = stem.slice(0, limit).replace(/-+$/, '');
  if ((!selected || name.length > localName.length) && !used.has(name)) return name;
  // Never include the key in a public name. Distinguish normalized IDs and
  // identical model IDs served by different endpoints or adapters.
  const hash = require('node:crypto').createHash('sha256')
    .update(JSON.stringify([endpoint,adapter,selected])).digest('hex').slice(0,9);
  // A 114-byte upstream ID leaves just 13 bytes before the slash.
  const unique = limit >= localName.length + 10
    ? stem.slice(0, limit - 10).replace(/-+$/, '') + '-' + hash : 'cvm-' + hash;
  requireThat(!used.has(unique), 'exists');
  return unique;
}
async function connect(input, write) {
  const adapter = input.adapter ?? 'openai-chat';
  const secret = input.api_key ?? '';
  const selected = input.model ?? '';
  requireThat(adapter === 'openai-chat' || adapter === 'openai-responses', 'adapter');
  requireThat(typeof secret === 'string' && /^[!-~]{0,4096}$/.test(secret), 'key');
  requireThat(selected === '' || validModel(selected),'model');
  const {url, privateNetwork, address} = await destination(input);
  const catalog = await request(new URL(url.href + '/models'),secret,null,address,12000);
  requireThat(Array.isArray(catalog?.data) && catalog.data.length <= 5000,'catalog');
  const models = [...new Set(catalog.data.map(m => m?.id).filter(id=>validModel(id) &&
    !(secret && id.includes(secret)) && !['__proto__','constructor','prototype'].includes(id)))];
  requireThat(models.length,'catalog');
  requireThat(!selected || models.includes(selected),'model');
  // Large inventories start disabled in OpenCodex. Do not unhide everything.
  requireThat(!write || selected || models.length < 20,'select');
  const chosen = selected ? [selected] : models;
  const rows = await providers();
  const same = rows.filter(p => localProvider(p.name) && p.adapter === adapter &&
    p.baseUrl?.replace(/\/$/, '') === url.href);
  // Discovery may list other models on an existing connection even when only
  // one was selected. Do not treat the entire discovery cache as registered.
  const listed = same.length ? new Set(await visible()) : new Set();
  const exists = same.some(p => (selected && p.defaultModel === selected) ||
    chosen.every(id => listed.has(p.name + '/' + id)));
  let name;
  if (write) {
    requireThat(!exists, 'exists');
    name = providerName(rows, url.href, adapter, selected, chosen);
    const provider = {
      baseUrl:url.href, adapter, allowPrivateNetwork:privateNetwork, authMode:'key',
      keyOptional:!secret, ...(secret ? {apiKey:secret} : {}),
      liveModels:true, ...(selected ? {selectedModels:[selected]} : {}),
      models:chosen, defaultModel:chosen[0], upstreamWebsocket:false,
    };
    // Registration only. Further edits remain in the original dashboard.
    requireThat(!(await providers()).some(p => p.name.toLowerCase() === name), 'exists');
    await admin('providers',{name,provider,setDefault:false});
    const saved = (await providers().catch(()=>[])).find(p => p.name === name);
    requireThat(saved && saved.adapter === adapter && saved.authMode === 'key' &&
      saved.baseUrl?.replace(/\/$/, '') === url.href && saved.defaultModel === chosen[0] &&
      !saved.disabled && (!secret || saved.hasApiKey) && saved.models?.includes(chosen[0]),
      'verify');
    // OpenCodex has a separate discovery/visibility stage. A saved provider
    // alone does not prove that any model is usable from a device.
    let ready = false;
    for(let round = 0;round < 3 && !ready;round++) {
      if (round) await new Promise(resolve => setTimeout(resolve, 750));
      try {
        const refresh = await admin('model-discovery/refresh',{provider:name});
        if (!refresh.ok) continue;
        if (selected) await admin('model-visibility',{provider:name,scope:'models',
          targets:[{id:selected}],enabled:true},'PUT');
        const slugs = await visible();
        ready = chosen.every(id => slugs.includes(name+'/'+id));
      } catch { /* A concurrent discovery may already be in progress. */ }
    }
    requireThat(ready,'verify');
  }
  return {ok:true, registered:write, provider:name, exists, count:chosen.length, available:models.length,
    preview:chosen.slice(0,12)};
}
function version(name) {
  try {
    const v = JSON.parse(read('/app/node_modules/' + name + '/package.json')).version;
    return typeof v === 'string' && /^[0-9][0-9a-zA-Z.+-]{0,48}$/.test(v) ? v : null;
  } catch { return null; }
}
// Read only the resolved provider and loopback target. The CLI defaults to
// openai on older images which did not write model_provider explicitly.
function configuredForOpenAI() {
  const check = spawnSync('/app/node_modules/.bin/bun', ['-e',`
    const cfg=Bun.TOML.parse(await Bun.file('/state/codex/config.toml').text());
    const active=cfg.profile ? cfg.profiles?.[cfg.profile] : {};
    if(!active || (active.model_provider ?? cfg.model_provider ?? 'openai')!=='openai' ||
       (active.openai_base_url ?? cfg.openai_base_url)!=='http://127.0.0.1:10101/v1' ||
       cfg.model_providers?.openai)process.exit(2);
  `],{stdio:'ignore',timeout:5000});
  return check.status===0;
}
function usableAccount(row) {
  return !!row && row.hasCredential===true && !row.needsReauth && !row.paused &&
    !row.selectionExcludedReason && !row.validationPending && !row.codexValidationPending &&
    (!row.health || row.health.status==='healthy');
}
function accountSummary(roster, signedIn) {
  const rows=Array.isArray(roster?.accounts)?roster.accounts:null;
  const main=rows?.find(a=>a?.isMain===true && a.slotKind==='native-main');
  const accounts=rows?.filter(a=>a?.isMain===false && a.slotKind==='pool') ?? [];
  // A Pod's CLI main slot is independent of OpenCodex's additional logins.
  // Never send account IDs, email, quota details, cookies or tokens to Windows.
  const mainReady=signedIn && usableAccount(main);
  const pooled=accounts.filter(usableAccount).length;
  return {
    account:!main?'unknown':mainReady?'recognized':'unavailable',
    roster:!!rows,
    poolTotal:accounts.length,
    poolReady:pooled,
    eligible:pooled+(mainReady?1:0),
  };
}
async function inspect() {
  const rows = await providers();
  const upstream = rows.find(p => p.name === 'openai');
  const local = rows.filter(p => localProvider(p.name));
  const cli = spawnSync(codex, ['--version'],{timeout:8000, encoding:'utf8',maxBuffer:2048});
  const login = spawnSync(codex,['login','status'],{timeout:8000,stdio:'ignore'});
  const accounts = await admin('codex-auth/accounts').catch(()=>null);
  return {ok:true, opencodex:version('@bitkyc08/opencodex'),
    caveman:version('@caveman-ai/cli'), codex:cli.status === 0 ?
      (/^codex-cli ([0-9][0-9a-zA-Z.+-]{0,48})\s*$/.exec(cli.stdout)?.[1] ?? null):null,
    login:login.status === 0 ? 'signed' : login.status === 1 ? 'missing' : 'unknown',
    ...accountSummary(accounts,login.status===0),
    openai:configuredForOpenAI() && !!upstream && !upstream.disabled && upstream.adapter==='openai-responses' &&
      upstream.authMode==='forward' && upstream.baseUrl==='https://chatgpt.com/backend-api/codex',
    mode:upstream?.codexAccountMode==='pool'?'pool':
      upstream?.codexAccountMode==='direct'?'direct':'unknown',
    shared:!local.length?'absent':local.every(p => p.disabled)?'disabled':'configured'};
}

async function visible() {
  const catalog = await modelCatalog();
  return catalog.models.filter(m => m.visibility!=='hide' && m.visibility!=='hidden'
    && m.supported_in_api!==false).map(m => m.slug);
}
function modelCatalog() {
  const version = versionOfClient();
  return request(new URL('http://127.0.0.1:10101/v1/models?client_version='+version),
    '',null,null,15000);
}
function versionOfClient() { return version('@openai/codex') || '0.177.3'; }

async function prepareProbe(model) {
  requireThat(configuredForOpenAI(),'provider');
  requireThat(typeof model === 'string' && model.length <= 128 && /^[A-Za-z0-9][\w.+:/-]*$/.test(model)
    && !model.includes('..') && !model.includes('//') && !model.endsWith('/'), 'model');
  const catalog = await modelCatalog();
  requireThat(catalog.models.some(m => m.slug===model && m.visibility!=='hide' &&
    m.visibility!=='hidden' && m.supported_in_api!==false),'model');
  const local = model.includes('/') && localProvider(model.split('/',1)[0]);
  if(!local) {
    const info=await inspect();
    requireThat(info.openai && info.mode==='pool' && info.roster &&
      info.eligible>0 && !model.includes('/'),'account');
  }
  return {catalog,local};
}
// Exactly one Codex generation may cross this temporary listener. Even when
// Codex retries, no auth header, tool traffic or other request is forwarded.
async function probe(model) {
  const {catalog,local}=await prepareProbe(model);
  const dir=fs.mkdtempSync('/tmp/caveman-probe-');
  const http=require('node:http');
  const expected='CVM_'+require('node:crypto').randomBytes(10).toString('hex');
  let used=false, status=0;
  const server=http.createServer(async (req,res)=>{
    if(req.url!=='/v1/responses'||req.method!=='POST'||used){
      res.writeHead(403).end(); return;
    }
    try {
      let size=0;
      const chunks=[];
      for await(const c of req){
        size+=c.length;
        requireThat(size<=2097152,'input');
        chunks.push(c);
      }
      const raw=Buffer.concat(chunks);
      if(used || !raw.includes(expected) || JSON.parse(raw).model!==model){
        res.writeHead(403).end();return;
      }
      used=true;
      const upstream=http.request('http://127.0.0.1:10101/v1/responses',{
        method:'POST',agent:false,signal:AbortSignal.timeout(65000),
        headers:{'content-type':'application/json',accept:'text/event-stream',
          'content-length':raw.length}
      },remote=>{
        status=remote.statusCode;
        res.writeHead(status,{'content-type':remote.headers['content-type']||'text/event-stream'});
        remote.on('error',()=>res.destroy()).pipe(res);
      });
      upstream.on('error',()=>res.destroy());
      res.on('close',()=>upstream.destroy());
      upstream.end(raw);
    }catch{res.destroy();}
  });
  try {
    await new Promise((ok,err)=>server.once('error',err).listen(0,'127.0.0.1',ok));
    fs.writeFileSync(dir+'/models.json',JSON.stringify(catalog),{mode:0o600});
    const args=['exec','--ignore-user-config','--ephemeral','--json','--sandbox','read-only',
      '--skip-git-repo-check','--cd',dir,'--model',model];
    for(const option of ['model_provider="openai"','openai_base_url="http://127.0.0.1:'+server.address().port+'/v1"',
      'model_catalog_json="'+dir+'/models.json"','log_dir="'+dir+'"','history.persistence="none"',
      'features.enable_request_compression=false','features.apps=false','analytics.enabled=false',
      'project_doc_max_bytes=0'])args.push('-c',option);
    const success=await new Promise(resolve=>{
      const proc=require('node:child_process').spawn(codex,[...args,'-'],{
        env:{PATH:process.env.PATH,HOME:dir,CODEX_HOME:dir,RUST_LOG:'off',NO_PROXY:'127.0.0.1',
          OTEL_SDK_DISABLED:'true',DO_NOT_TRACK:'1'},cwd:dir,
        stdio:['pipe','pipe','ignore'],timeout:75000,killSignal:'SIGKILL',detached:true});
      let output='',tooLarge=false;
      proc.stdout.setEncoding('utf8').on('data',chunk=>{
        if(output.length+chunk.length>2097152){tooLarge=true;proc.kill('SIGKILL');return;}
        output+=chunk;
      });
      proc.on('error',()=>resolve(false));
      proc.on('close',code=>{
        if(code===null && proc.pid)try { process.kill(-proc.pid,'SIGKILL'); } catch {}
        let match=false,complete=false,failed=tooLarge;
        for(const line of output.split('\n')){
          if(!line.trim())continue;
          let evt;try{evt=JSON.parse(line)}catch{continue}
          if(evt.type==='item.completed' && evt.item?.type==='agent_message')
            match=evt.item.text?.trim()===expected;
          if(evt.type==='turn.completed')complete=true;
          if(evt.type==='turn.failed')failed=true;
        }
        resolve(code===0 && match && complete && !failed);
      });
      proc.stdin.on('error',()=>{});
      proc.stdin.end('Respond only with the following exact string, no tools or extra text: '+expected+'\n');
    });
    requireThat(used && status>=200 && status<300,'response');
    requireThat(success,'answer');
    return {ok:true,http:status,provider:'openai',local};
  } finally {
    server.close();server.closeAllConnections();
    fs.rmSync(dir,{recursive:true,force:true});
  }
}

async function run() {
  const task = process.argv[1];
  if (task === 'components') return inspect();
  if (task === 'pool-login' || task === 'browser-login') return browserLogin(task);
  if (task === 'enable-pool') {
    requireThat(process.env.CLIENT_AUTH_MODE === 'server','auth_mode');
    const prior=await inspect();
    requireThat(prior.openai && ['direct','pool'].includes(prior.mode),'provider');
    if (prior.mode==='direct')
      await admin('providers?name=openai',{codexAccountMode:'pool'},'PATCH');
    const current=await inspect();
    requireThat(current.openai && current.mode==='pool','auth_mode');
    return current;
  }
  requireThat(task === 'test' || task === 'add' || task==='probe','input');
  const raw = fs.readFileSync(0);
  requireThat(raw.length>0 && raw.length<=16384,'input');
  let input;
  try { input=JSON.parse(raw); } catch { throw new Problem('input'); }
  requireThat(input && typeof input==='object' && !Array.isArray(input),'input');
  if(task==='probe')return probe(input.model);
  return connect(input, task==='add');
}
run().then(result => console.log(JSON.stringify(result))).catch(e => {
  const code = e instanceof Problem ? e.message :
    ['ENOTFOUND','EAI_AGAIN'].includes(e?.code) ? 'dns' :
    /CERT|SELF_SIGNED|TLS|SSL|UNABLE_TO_VERIFY/.test(String(e?.code)) ? 'tls' : 'network';
  console.log(JSON.stringify({ok:false,code}));
});
