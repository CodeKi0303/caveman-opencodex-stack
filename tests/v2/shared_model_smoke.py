"""Exercise two private Pods against one fixture on disjoint Podman networks.

Requires rootless Podman with a trusted, already loaded Caveman image. Does not
publish any host port, pull, or contact a real provider. All test identities are
fresh. Keep subprocess output private: a failure identifies only the stage.
"""
from pathlib import Path
import argparse
import json
import os
import secrets
import shutil
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
SCRIPT = (HERE.parent.parent/'crates/cavectl/src/lifecycle/pod_tools.cjs').read_text(encoding='utf-8')
COMPARE = (HERE.parent.parent/'crates/cavectl/src/lifecycle/connections.cjs').read_text(encoding='utf-8')


def call(*args, stdin=b'', timeout=120):
    proc = subprocess.run(args, input=stdin, capture_output=True, timeout=timeout)
    if proc.returncode:
        raise RuntimeError(f"{args[0]} {args[1]} failed, exit {proc.returncode}")
    return proc.stdout


def pod(*args, **kwargs):
    return call('podman', *args, **kwargs).decode().strip()


def identity(directory, name):
    call('openssl', 'req', '-x509', '-nodes', '-newkey', 'rsa:2048', '-days', '1',
         '-subj', '/CN='+name, '-addext', 'subjectAltName=DNS:'+name,
         '-keyout', str(directory/'fixture.key'), '-out', str(directory/'fixture.crt'))


def main(image, replacement=None):
    if not os.geteuid() or any(not ref.startswith('localhost/caveman-stack:') for ref in (image,replacement or image)):
        raise RuntimeError('Use rootless Podman and a local test image.')
    os.umask(0o077)
    tag = 'cvm-test-'+secrets.token_hex(6)
    networks, containers = [], []
    def launch(suffix, *options, after=(), selected=image):
        ref = pod('run','-d','--pull=never','--name',tag+suffix,'--http-proxy=false',
                  '--cap-drop=ALL','--security-opt=no-new-privileges','--log-driver=none',
                  *options, selected, *after)
        if not ref.isalnum() or len(ref) != 64:
            raise RuntimeError('Unknown container receipt')
        containers.append(ref)
        return ref

    def operate(ref, op, body=None):
        return json.loads(pod('exec','-i',ref,'/usr/local/bin/node','-e',SCRIPT,op,
                              stdin=json.dumps(body).encode()))

    def wait_ready(ref):
        for _ in range(50):
            try:
                pod('exec',ref,'/app/caveman-supervisor','health')
                return
            except RuntimeError:
                time.sleep(.5)
        raise RuntimeError('Test Pod startup')

    def inventory(ref, challenge):
        result=json.loads(pod('exec','-i',ref,'/usr/local/bin/node','-e',COMPARE,stdin=challenge))
        assert result['version']==1 and result['shared'] and len(result['providers'])>=2
        return result

    with tempfile.TemporaryDirectory(prefix='cvm-fixture-') as tmp:
        base = Path(tmp)
        srv = base/'server'
        srv.mkdir()
        identity(srv,'model-lab')
        shutil.copyfile(HERE/'shared_model_fixture.cjs',srv/'app.cjs')
        for member in ['alice','bob']:
            (srv/member).write_text(secrets.token_hex(32))
        try:
            for side in ['a','b']:
                name=tag+'-'+side
                pod('network','create','--internal','--disable-dns',name)
                networks.append(name)
            endpoint=launch('-model','--network',networks[0],'--network',networks[1],
                            '-v',f'{srv}:/fixture:ro,Z','--entrypoint','/usr/local/bin/node',after=('/fixture/app.cjs',))
            addresses=json.loads(pod('inspect','-f','{{json .NetworkSettings.Networks}}',endpoint))
            users=[]
            for i,member in enumerate(['alice','bob']):
                dest=base/member
                for name in ['certs','secrets','state']:
                    (dest/name).mkdir(parents=True)
                identity(dest,member)
                (dest/'fixture.key').rename(dest/'secrets/server.key')
                (dest/'fixture.crt').rename(dest/'certs/server.crt')
                shutil.copyfile(srv/'fixture.crt',dest/'certs/fixture.crt')
                (dest/'secrets/devices.json').write_text('{"devices":[]}')
                for key in ['admin-key','gateway-key']:
                    (dest/'secrets'/key).write_text(secrets.token_hex(32))
                ip=addresses[networks[i]]['IPAddress']
                options=('--network',networks[i],'--add-host','model-lab:'+ip,
                       '-v',f'{dest}/state:/state:Z','-v',f'{dest}/certs:/certs:ro,Z',
                       '-v',f'{dest}/secrets:/run/secrets:ro,Z','-e','CLIENT_AUTH_MODE=server')
                ref=launch('-'+member,*options)
                state=json.loads(pod('inspect','-f','{{json .NetworkSettings.Networks}}',ref))
                assert set(state)=={networks[i]}
                users.append((ref,options))
            print('Two disjoint test networks. Only the model service joins both.',flush=True)
            for (ref,options),member,adapter in zip(users,['alice','bob'],['openai-chat','openai-responses']):
                wait_ready(ref)
                info=operate(ref,'components')
                assert info['ok'] and info['shared']=='absent' and info['openai']
                assert info['mode']=='pool' and info['login']=='missing'
                payload=dict(base_url='https://model-lab:8061/v1',api_key=(srv/member).read_text(),
                             adapter=adapter,model='lab-code')
                for url,code in [('http://model-lab:8060/v1','https'), ('https://127.0.0.1/v1','address'),
                                 ('https://username@model-lab:8061/v1','address'), ('https://model-lab:8061/v1?q=v','address')]:
                    assert operate(ref,'test',dict(payload,base_url=url))['code']==code
                result=operate(ref,'test',payload)
                assert result['ok'] and not result['registered'] and result['available']==2
                assert operate(ref,'components')['shared']=='absent'
                slugs = []
                challenge=secrets.token_bytes(32)
                first = None
                for model in ['lab-code', 'lab-chat']:
                    request = dict(payload,model=model)
                    result=operate(ref,'add',request)
                    if not result['ok']:
                        raise RuntimeError('Registration stage: '+result.get('code','failed'))
                    assert result['registered'] and result['count']==1 and result['preview']==[model]
                    assert result['provider']=='caveman-local-'+model
                    slugs.append(result['provider']+'/'+model)
                    assert operate(ref,'add',request)['code']=='exists'
                    info=operate(ref,'components')
                    assert info['openai'] and info['shared']=='configured'
                    current=inventory(ref,challenge)
                    if first:
                        assert set(first['providers']) < set(current['providers'])
                        assert first['accounts']==current['accounts'] and first['main']==current['main']
                    first=current
                for slug in slugs:
                    test=operate(ref,'probe',{'model':slug})
                    if not test.get('ok'):
                        raise RuntimeError('Codex test: '+test.get('code','failed'))
                    assert test['provider']=='openai' and test['http']==200 and test['local']
                print(adapter,'two models on one endpoint and both Pod Codex responses confirmed',flush=True)
                if replacement:
                    # Only the newly launched fixture can be removed. Reuse the
                    # same state, trust and identity, without another add call.
                    challenge=secrets.token_bytes(32)
                    before=inventory(ref,challenge)
                    assert ref in containers
                    pod('stop','--time','12',ref)
                    pod('rm',ref)
                    containers.remove(ref)
                    upgraded=launch('-'+member,*options,selected=replacement)
                    wait_ready(upgraded)
                    after=inventory(upgraded,challenge)
                    for key in ('providers','clients','accounts'):
                        assert set(before[key]) <= set(after[key]),'retained items changed'
                    assert before['settings']==after['settings'] and before['main']==after['main']
                    assert operate(upgraded,'components')['shared']=='configured'
                    for slug in slugs:
                        response=operate(upgraded,'probe',{'model':slug})
                        assert response.get('ok') and response['http']==200 and response['local']
                    print(adapter,'replacement, saved connections and both responses confirmed',flush=True)
            counts=json.loads(pod('exec',endpoint,'node','-e',
                "fetch('http://127.0.0.1:8060/counters').then(r=>r.json()).then(d=>console.log(JSON.stringify(d)))"))
            if counts['rejected'] or counts['totals']['public']['completion'] or any(
                counts['totals'][m]['completion']!=(4 if replacement else 2) for m in ['alice','bob']):
                raise RuntimeError('Unexpected credential or inference count')
            print('Distinct credentials and exact response counts confirmed',flush=True)
        finally:
            for ref in reversed(containers):
                subprocess.run(['podman','rm','-f','-t','3',ref],capture_output=True,timeout=45)
            for net in networks:
                pod('network','rm',net)


if __name__=='__main__':
    arg=argparse.ArgumentParser()
    arg.add_argument('--image',required=True)
    arg.add_argument('--replacement-image',help='Local, preloaded compatible image to test after registration')
    args=arg.parse_args()
    main(args.image,args.replacement_image)
