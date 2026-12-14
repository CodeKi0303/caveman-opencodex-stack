#!/usr/bin/env python3
"""Exercise actual packages then replace only the model endpoint with a synthetic fixture."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
IMAGE = sys.argv[1] if len(sys.argv) > 1 else 'localhost/caveman-stack:v2-test'
CLIENT = ROOT / 'target/release/caveman-client'


def call(*args, **kwargs):
    return subprocess.run(args, check=True, capture_output=True, timeout=40, **kwargs).stdout.decode().strip()


def attempt(probe):
    deadline = time.monotonic() + 30
    while True:
        try:
            return probe()
        except (OSError, http.client.HTTPException, subprocess.CalledProcessError):
            if time.monotonic() >= deadline:
                raise RuntimeError('Timed out waiting for the isolated test service') from None
            time.sleep(.25)


def run(home, fixture, catalog=None, full=False):
    instance = home / '.local/share/caveman/instances/lab'
    state, secure, certs = [instance / name for name in ('state', 'secrets', 'certs')]
    for p in state, secure, certs:
        p.mkdir(parents=True, mode=0o700)
    cert = certs / 'server.crt'
    key, admin = secrets.token_hex(32), secrets.token_hex(32)
    db = {'devices': [{'id': 'test', 'sha256': hashlib.sha256(key.encode()).hexdigest(), 'revoked': False}]}
    (secure / 'devices.json').write_text(json.dumps(db))
    (secure / 'gateway-key').write_text(secrets.token_hex(32))
    (secure / 'admin-key').write_text(admin)
    call('openssl', 'req', '-x509', '-nodes', '-newkey', 'rsa:2048', '-days', '1',
         '-subj', '/CN=smoke', '-addext', 'subjectAltName=IP:127.0.0.1',
         '-addext', 'basicConstraints=critical,CA:FALSE',
         '-keyout', secure / 'server.key', '-out', cert)
    context = ssl.create_default_context(cafile=str(cert))
    extra = []
    if fixture:
        upstream = home / 'fixture.ts'
        upstream.write_bytes((ROOT / 'tests/v2/upstream.ts').read_bytes())
        (home/'models.json').write_text(json.dumps(catalog))
        extra = ['-v', f'{upstream}:/app/src/opencodex.ts:ro,Z','-v',f'{home}/models.json:/tmp/models.json:ro,Z']
    if full:
        (state/'opencodex').mkdir()
        provider = {'adapter':'openai-responses', 'baseUrl':'http://127.0.0.1:16321/v1',
                    'apiKey':'synthetic-dummy', 'allowPrivateNetwork':True, 'models':['cave-smoke'],
                    'defaultModel':'cave-smoke','liveModels':False}
        config = catalog
        config['providers']['fixture'] = provider
        config['defaultProvider'] = 'fixture'
        (state/'opencodex/config.json').write_text(json.dumps(config))
        upstream = (ROOT / 'tests/v2/upstream.ts').read_text()
        upstream = upstream[upstream.index('Bun.serve({\n'):].replace('port: 10101','port: 16321')
        upstream = upstream.replace("req.headers.has('authorization')", "req.headers.get('authorization') !== 'Bearer synthetic-dummy'")
        (home/'external.ts').write_text(upstream)
        extra = ['-v', f'{home}/external.ts:/tmp/external.ts:ro,Z']
    # Also cover an existing unit without GATEWAY_BIND, followed by the
    # mapped listeners used for a newly installed Pod with admin port 10100.
    gateway_target, admin_target = (18787, 21000) if full or fixture else (8080, 8443)
    if full or fixture:
        extra.extend(['-e', f'GATEWAY_BIND=0.0.0.0:{gateway_target}'])
    container = call('podman', 'run', '--detach', '--pull=never', '--cap-drop=all',
                     '--security-opt=no-new-privileges', '--network=slirp4netns:port_handler=slirp4netns',
                     '-e', f'ADMIN_BIND=0.0.0.0:{admin_target}', '-p', f'127.0.0.1::{gateway_target}',
                     '-p', f'127.0.0.1::{admin_target}',
                     '-v', f'{state}:/state:Z', '-v', f'{secure}:/run/secrets:ro,Z',
                     '-v', f'{certs}:/certs:ro,Z', *extra, IMAGE)
    try:
        def port(n):
            return int(call('podman', 'port', container, str(n)).rsplit(':', 1)[1])
        api_port, admin_port = port(gateway_target), port(admin_target)

        def request(path, body=None, expected=200, headers=None, management=False, local=None):
            c = (http.client.HTTPConnection('127.0.0.1', local, timeout=8) if local else
                 http.client.HTTPSConnection('127.0.0.1', admin_port if management else api_port,
                                             context=context, timeout=10))
            h = dict(headers) if headers is not None else {'x-caveman-gateway-key': key}
            if body is not None:
                h['content-type'] = 'application/json'
            try:
                c.request('GET' if body is None else 'POST', path,
                          None if body is None else json.dumps(body).encode(), h)
                res = c.getresponse()
                data = res.read()
                assert res.status == expected, f'{path} expected {expected}, got {res.status}'
                return data
            finally:
                c.close()

        attempt(lambda: call('podman', 'exec', container, '/app/caveman-supervisor', 'health'))
        assert json.loads(request('/healthz', headers={}))['ok']
        request('/v1/models', expected=401, headers={})
        request('/v1/stack-info')
        request('/', management=True, expected=401, headers={})
        request('/', management=True, headers={'authorization': 'Bearer ' + admin})
        rpc = {'jsonrpc': '2.0', 'id': 1, 'method': 'tools/list'}
        assert json.loads(request('/mcp', rpc))['result']['tools'][0]['name'] == 'caveman_retrieve'
        if not fixture:
            import base64
            basic = base64.b64encode(f'admin:{admin}'.encode()).decode()
            request('/api/config', management=True, headers={'authorization':'Basic '+basic})
        if full:
            # Fake only the browser callback receiver. Real OAuth must stay interactive.
            receiver = '''const http = require('node:http')
const server=http.createServer((req,res)=>{
  if(req.url.startsWith('/auth/callback?') && req.headers.host==='localhost:1455'){
    res.writeHead(302,{location:'http://localhost:1455/success?test=1'})
    res.end()
  }else if(req.url==='/success?test=1'){
    res.end('ok')
    server.close()
  }else{ res.writeHead(400); res.end() }
}).listen(1455,'127.0.0.1')'''
            call('podman','exec','--detach',container,'node','-e',receiver)
            attempt(lambda: call('podman','exec',container,'node','-e',
                                'require("net").connect(1455,"127.0.0.1").on("connect",()=>process.exit(0))'))
            callback = b'http://localhost:1455/auth/callback?code=sample&state=fixture\n'
            result = call('podman','exec','-i',container,'/app/caveman-supervisor','callback',input=callback)
            assert not result
            print('PASS isolated OAuth callback redirect with synthetic code')
            call('podman','exec','--detach',container,'/app/node_modules/.bin/bun','/tmp/external.ts')
            def ready():
                return call('podman','exec',container,'node','-e',
                            'require("net").connect(16321,"127.0.0.1").on("connect",()=>process.exit(0))')
            attempt(ready)
            data = request('/v1/responses', {'model':'fixture/cave-smoke', 'input':[{'role':'user','content':'Hello'}], 'stream':True})
            assert b'CAVEMAN_SMOKE_OK' in data, 'Full-stack streaming provider failed'
            print('PASS real Gateway -> Caveman -> OpenCodex -> isolated Responses provider')
        if not fixture and not full:
            assert call('podman', 'exec', container, '/app/node_modules/.bin/codex', '--version')
            models = json.loads(request('/v1/models?client_version=0.177.3'))
            print('Real catalog entries', len(models.get("models", [])))
            config = json.loads((state / 'opencodex/config.json').read_text())
            assert config['providers']['openai']['codexAccountMode'] == 'pool'
            print('PASS real OpenCodex + Caveman + Codex CLI, TLS, admin, device gate and MCP discovery')
            return models, config
        if fixture:
            print('PASS synthetic upstream startup and authorization')
            originals = [{'id': i, 'state': 'healthy', 'service': 'sample-service',
                          'message': 'Health check completed successfully', 'elapsed_ms': 12}
                         for i in range(500)]
            output = json.dumps(originals, separators=(',', ':'))
            body = {'model': 'synthetic', 'stream': True, 'input': [
                {'role': 'user', 'content': 'Check status'},
                {'type': 'function_call', 'name': 'get_status', 'call_id': 'call_test', 'arguments': '{}'},
                {'type': 'function_call_output', 'call_id': 'call_test', 'output': output}]}
            def response(local=None, compress=True):
                headers = {'authorization': 'Bearer dummy-local', 'chatgpt-account-id': 'dummy'}
                if not local:
                    headers.update({'x-caveman-gateway-key':key, 'x-caveman-compression':'on' if compress else 'off'})
                stream = request('/v1/responses', body, headers=headers, local=local)
                assert stream.endswith(b'data: [DONE]\n\n')
                return json.loads(stream.splitlines()[0].removeprefix(b'data: '))
            assert response(compress=False)['bytes'] == len(output)
            compressed = response()
            assert compressed.get('handle') and 0 < compressed['bytes'] < len(output), 'Missing recovery marker'
            rpc.update(method='tools/call', params={'name':'caveman_retrieve', 'arguments':{'recovery_handle':compressed['handle']}})
            recovered = json.loads(request('/mcp', rpc))
            assert 'result' in recovered and not recovered['result'].get('isError'), 'MCP recovery failed'
            assert json.loads(recovered['result']['content'][0]['text']) == originals
            for path in ('/v1/images/generations', '/v1/messages'):
                assert json.loads(request(path, {'model':'synthetic'}))['path'] == path
            print(f"PASS Responses SSE, {len(output)} -> {compressed['bytes']} chars, 500/500 records restored, image/messages routes")
        env = {'PATH': os.environ['PATH'], 'HOME': str(home)}
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            local = sock.getsockname()[1]
        (instance / 'instance.json').write_text(json.dumps({'bind':'127.0.0.1', 'port':api_port, 'admin_port':admin_port, 'auth':'server'}))
        conn = home / 'test.caveconn'
        pw = (secrets.token_hex(24)+'\n').encode()
        call(CLIENT, 'issue', 'lab', 'local', '--port', str(local), '--admin', '--out', conn, '--password-stdin', env=env, input=pw)
        call(CLIENT, 'import', conn, '--password-stdin', env=env, input=pw)
        per_device = json.loads((home / '.config/caveman-client/credentials/local.secret').read_text())[2]
        assert per_device != admin
        admin_headers = {'authorization':'Bearer ' + per_device}
        request('/', management=True, headers=admin_headers)
        request('/', management=True, headers={'authorization':'Bearer ' + key}, expected=401)
        call(CLIENT, 'sync', env=env)
        assert 'days' in json.loads(call(CLIENT, 'usage', env=env))
        bridge = subprocess.Popen([CLIENT,'bridge'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            attempt(lambda: request('/healthz', headers={}, local=local))
            if fixture:
                assert response(local).get('handle')
            request('/mcp', rpc, expected=401, headers={}, local=local)
            cli = home/'codex'
            binary = '/app/node_modules/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl/bin/codex'
            call('podman','cp', f'{container}:{binary}', cli)
            (home/'.codex').mkdir()
            call(CLIENT, 'apply', env=env)
            model = 'fixture/cave-smoke' if full else catalog['models'][0]['slug']
            env.update(CODEX_HOME=str(home/'.codex'), CODEX_API_KEY='dummy-for-fixture', OPENAI_API_KEY='dummy-for-fixture',
                       NO_PROXY='127.0.0.1,localhost', HTTPS_PROXY='http://127.0.0.1:1', HTTP_PROXY='http://127.0.0.1:1')
            proc = subprocess.run([cli, 'exec', '--ephemeral', '--skip-git-repo-check', '--sandbox','read-only',
                                   '-m', model, 'Reply with the test marker.'], env=env, cwd=home,
                                  timeout=45, capture_output=True)
            assert proc.returncode == 0 and b'CAVEMAN_SMOKE_OK' in proc.stdout, (
                'Codex CLI test failed', proc.returncode, [str(code) for code in (401,403,404,415,502,503) if str(code).encode() in proc.stderr])
            print('PASS real Codex CLI using managed config and synthetic streaming provider, real OpenCodex =', full)
            call(CLIENT, 'devices', 'lab', '--revoke', 'local', env=env)
            request('/v1/models', local=local, expected=401, headers={})
            request('/', management=True, headers=admin_headers, expected=401)
            print('PASS per-device admin and client revocation, local bridge, pinned TLS, catalog refresh and live device revocation')
        finally:
            bridge.terminate()
            bridge.wait(timeout=10)
    finally:
        call('podman', 'rm', '--force', '--time', '2', container)


if __name__ == '__main__':
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix='caveman-v2-packages-') as tmp:
        catalog, config = run(Path(tmp), False)
    with tempfile.TemporaryDirectory(prefix='caveman-v2-full-') as tmp:
        run(Path(tmp), False, config, full=True)
    with tempfile.TemporaryDirectory(prefix='caveman-v2-smoke-') as tmp:
        run(Path(tmp), True, catalog)
