// Run the embedded controller script against isolated provider/catalog fixtures.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(
  path.join(__dirname, '../../crates/cavectl/src/lifecycle/pod_tools.cjs'), 'utf8',
).split('run().then(')[0];

const endpoint = 'https://models.example.org/v1';
function fixture(ids, initial = []) {
  const openai = { name: 'openai', adapter: 'openai-responses', authMode: 'forward',
    baseUrl: 'https://chatgpt.com/backend-api/codex', codexAccountMode: 'pool' };
  const rows = [openai, ...initial];
  const posts = [];
  const f = vm.createContext({ require, process: { env: {} }, URL, AbortSignal, setTimeout });
  vm.runInContext(source, f);
  f.destination = async input => ({ url: new URL(input.base_url), privateNetwork:false, address: {} });
  f.configuredForOpenAI = () => true;
  f.request = async () => ({data:ids.map(id => ({id}))});
  f.modelCatalog = async () => ({ models:rows.flatMap(p =>
    (p.disabled ? [] : p.selectedModels || p.models || []).map(id => ({ slug:p.name+'/'+id }))) });
  f.providers = async () => rows;
  f.admin = async (route, body, method) => {
    if (route === 'providers') {
      const {name, provider, setDefault} = body;
      assert.equal(setDefault, false);
      assert.ok(!rows.some(p => p.name === name));
      assert.match(name, /^[a-z0-9][a-z0-9-]{0,62}[a-z0-9]$/);
      posts.push(body);
      rows.push({name, ...provider, hasApiKey:!!provider.apiKey,
        // A live catalog can list IDs other than those selected for routing.
        models:[...ids]});
    } else if (route === 'model-discovery/refresh') {
      assert.equal(body.provider, posts.at(-1).name);
    } else if (route === 'model-visibility') {
      assert.equal(method, 'PUT');
      assert.equal(body.provider, posts.at(-1).name);
      assert.equal(body.targets[0].id, posts.at(-1).provider.defaultModel);
    } else throw Error('Unexpected call');
    return {ok:true};
  };
  const connect = (model, write = true, base_url = endpoint) =>
    f.connect({model,base_url,api_key:'fixture-private-key'},write);
  return { f, rows, posts, connect };
}

test('two selected IDs at one URL have separate routes, preserving the original IDs and OpenAI', async () => {
  const ids = ['Lab/Code:Q4', 'Lab/Chat:Q8'];
  const { f, rows, posts, connect } = fixture(ids);
  const original = JSON.stringify(rows[0]);
  for (const id of ids) {
    const result = await connect(id);
    assert.equal(result.count,1);
    assert.equal(result.preview[0],id);
    assert.equal(result.provider, id === ids[0] ? 'caveman-local-lab-code-q4' : 'caveman-local-lab-chat-q8');
    assert.ok(!JSON.stringify(result).includes('fixture-private-key'));
    assert.equal(posts.at(-1).provider.selectedModels[0],id);
    assert.equal(posts.at(-1).provider.models[0],id);
    assert.equal(posts.at(-1).provider.defaultModel,id);
    await assert.rejects(connect(id), /exists/);
  }
  for (const [i, id] of ids.entries()) {
    assert.equal((await f.prepareProbe(posts[i].name+'/'+id)).local,true);
  }
  assert.equal(posts.length,2);
  assert.equal(JSON.stringify(rows[0]),original);
});

test('existing Alpha.12 provider, prior credentials and manually configured providers survive', async () => {
  const legacy = { name:'caveman-local', adapter:'openai-chat', baseUrl:endpoint+'/',
    models:['old','new'], selectedModels:['old'], defaultModel:'old', apiKey:'previous' };
  const collision = {name:'caveman-local-new',baseUrl:'https://other.invalid/v1', models:['new']};
  const before = JSON.stringify([legacy,collision]);
  const {f, connect, posts} = fixture(['old','new'],[legacy,collision]);
  assert.equal((await f.prepareProbe('caveman-local/old')).local,true);
  assert.equal((await connect('old',false)).exists,true);
  await assert.rejects(connect('old'), /exists/);
  assert.equal((await connect('new',false)).exists,false);
  assert.equal(posts.length,0);
  const result = await connect('new');
  assert.match(result.provider,/^caveman-local-new-[a-f0-9]{9}$/);
  assert.equal(JSON.stringify([legacy,collision]),before);
  assert.equal(posts.length,1);
});

test('long IDs, colliding normalized IDs and the same ID on different hosts remain distinct', async () => {
  const ids = ['family/v1','family:v1','family-v1','A'.repeat(114)];
  const { f, connect } = fixture(ids);
  const names = new Set();
  for (const id of [...ids,ids[0]]) {
    const result = await connect(id,true,names.size === 4 ? 'https://different.example.org/v1' : endpoint);
    assert.ok(!names.has(result.provider));
    names.add(result.provider);
    const slug = result.provider+'/'+id;
    assert.ok(slug.length<=128);
    assert.equal((await f.prepareProbe(slug)).local,true);
  }
});

test('blank selection still lists or registers an entire small catalog and never auto-enables a large one', async () => {
  const { connect, posts } = fixture(['one','two']);
  assert.equal((await connect('',false)).count,2);
  assert.equal(posts.length,0);
  const saved = await connect('');
  assert.equal(saved.provider,'caveman-local');
  assert.equal(saved.count,2);
  await assert.rejects(connect('two'), /exists/);
  const large = fixture(Array.from({length:20},(_,i)=>'model'+i));
  await assert.rejects(large.connect(''), /select/);
  await assert.rejects(large.connect('not-listed'), /model/);
  assert.equal(large.posts.length,0);
  assert.equal((await large.connect('model1')).count,1);
});
