"""Offline view tests for the embedded Control Room, no live device or service."""
from pathlib import Path
import tempfile,json,os,re,shutil,subprocess
ui=Path(__file__).resolve().parents[2]/'crates/windows/src/control/surface'
js=(ui/'app.js').read_text(encoding='utf8')
css=(ui/'app.css').read_text(encoding='utf8')
template='<!doctype html><html><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>'+css+'</style></head><body><div id="root"></div><script>window.requests=[]; window.ipc={postMessage:m=>{if(m!=="ready")requests.push(m==="cancel-oauth"?{cmd:-1,fields:{}}:JSON.parse(m))}};'+js+'</script><script>'
profile=dict(name='mainpc',url='https://workshop:18787',port=18788,web=18801,compression=True,applied=True,claude=False,model='코딩 모델',metadata=dict(context=128000,reasoning='보통'),online=True,recent=['WSL · Ubuntu 24.04','작업실 PC'],remote={'WSL · Ubuntu 24.04':dict(applied=True,verified=True,local=19140,compression=True,version='0.177.3',models=3),'작업실 PC':dict(applied=False,verified=False,local=19510,compression=True,version='0.177.3',models=3)})
group=dict(preference=dict(model='코딩 모델',automatic=True,revision=1),models=[dict(slug='코딩 모델',context=128000,reasoning='보통'),dict(slug='문서 모델',context=64000,reasoning='낮음'),dict(slug='기본 제공 모델',context=96000)],devices=[dict(device='mainpc',state='applied',current=True,revision=1),dict(device='pcw01',state='applied',current=False,revision=1),dict(device='pcl01',state='waiting',current=False,revision=0)])
fields={'9':'사용 중','11':'연결된 기기의 현재 상태를 확인하세요.','121':'연결 상태를 확인했습니다.','201':'homebox','203':'192.168.1.20','229':'homebox · user','230':'환경 확인 결과','231':'도구 설치','473':'이 PC → 작업실 서버','474':'일반 포트 18787','475':'웹 포트 18801','501':'DNS · HTTPS','476':'연결 확인 완료','504':'선택한 Pod에만 적용','505':'외부 통신','506':'DNS','507':'HTTPS','508':'확인 필요','465':'삭제 대상','466':'연결된 기기에 영향','467':'데이터 보관','468':'이름을 입력하세요.'}
state=dict(version='2.0.0-alpha.6-preserve.1',bundle='localhost/caveman-stack:v2.0.0-alpha.6',ko=True,epoch=1,busy=False,failed=False,fields=fields,disabled=[],checked={'108':True,'109':False,'517':True},profile=profile,profiles=['mainpc','laptop'],aliases=['homebox','lab'],targets=profile['recent'],selected=0,pods=[dict(name='작업실 서버',endpoint='https://workshop:18787',port=18787,web=18801,status='실행 중',forward=False,active=True)],ssh=dict(host='homebox',owner='user'),group=group,components=dict(roster=True,eligible=0,poolReady=0,poolTotal=0,login='missing',mode='pool',openai=True,shared='absent',account='unknown',opencodex='2.100.22',caveman='5.1.0',codex='0.177.3'),issuer=False,upgrade=False,last=0)
browser=os.environ.get('CHROME_PATH') or shutil.which('chromium') or shutil.which('google-chrome') or r'C:\Program Files\Google\Chrome\Application\chrome.exe'
testjs=Path(__file__).with_name("control_room_views.js").read_text(encoding='utf8')
import html as htmlutil
with tempfile.TemporaryDirectory(prefix='domtest-',) as tmp:
 f=Path(tmp)/'case.html'
 runner=template+'const seed='+json.dumps(state)+';\n'+testjs+'</script></body></html>'
 f.write_text(runner,encoding='utf8')
 cmd=[browser,'--headless','--user-data-dir='+str(Path(tmp)/'prof'),'--disable-background-networking','--no-first-run','--no-default-browser-check','--disable-sync','--disable-extensions','--host-resolver-rules=MAP * ~NOTFOUND','--window-size=1280,1000','--hide-scrollbars','--virtual-time-budget=2500','--dump-dom',f.as_uri()]
 res=subprocess.run(cmd,capture_output=True,timeout=45,creationflags=getattr(subprocess,'CREATE_NO_WINDOW',0))
 last=re.search(r'<pre id="completed">(.*?)</pre>',res.stdout.decode('utf8',errors='replace'))
 assert last
 v=json.loads(htmlutil.unescape(last[1]))
 print("cases",v['cases'],"checks",v['checks'],"error",v.get('error'),"issues",len(v["issues"]),v["issues"][:6])
 assert not v.get('error') and v['cases']>=500 and not v['issues']
