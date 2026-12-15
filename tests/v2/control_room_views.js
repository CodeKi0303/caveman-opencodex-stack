(() => {
  'use strict';
  const root = document.querySelector('#root');
  const info = { cases: 0, checks: 0, issues: [] };
  const assert = (v, msg) => {
    info.checks++;
    if (!v) throw new Error(msg);
  };
  const main = () => root.querySelector('main');
  function test(name) {
    info.cases++;
    const title = main()?.querySelector('h2')?.textContent;
    if (name) assert(title?.includes(name), 'expected ' + name + ', got ' + title);
    assert(!!title, 'no title');
    assert(!/\b(null|undefined|NaN)\b/.test(root.innerText), 'placeholder text on ' + title);
    const b = root.getBoundingClientRect();
    for (const x of root.querySelectorAll('div,main,nav,input,span,select,button,header,strong,label')) {
      if (!x.getClientRects().length) continue;
      const r = x.getBoundingClientRect();
      if (
        r.left < b.left - 2 ||
        r.right > b.right + 2 ||
        (!x.matches('input,select') && x.clientWidth > 0 && x.scrollWidth > x.clientWidth + 3)
      )
        info.issues.push([b.width, title, x.tagName, x.className, Math.round(r.width), x.scrollWidth]);
    }
  }
  const click = (name, scope = root) => {
    const target = [...scope.querySelectorAll('button')].find(
      (el) =>
        el.getClientRects().length &&
        (String(el.dataset.action) === String(name) ||
          el.textContent.trim() === name ||
          el.getAttribute('aria-label') === name ||
          (el.classList.contains('choice') && el.innerText.includes(name))),
    );
    assert(!!target, 'missing ' + name);
    assert(!target.disabled, 'disabled ' + name);
    target.click();
  };
  function set(id, v) {
    const el = root.querySelector('#f' + id);
    assert(!!el, 'input ' + id);
    el.value = String(v);
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }
  const sent = (cmd) => {
    const event = window.requests.shift();
    assert(event?.cmd === cmd, 'action ' + cmd + ' vs ' + event?.cmd);
    return event.fields;
  };
  let epoch = 0;
  const scene = (page, other = {}) => window.caveman({ ...seed, page, epoch: ++epoch, ...other });
  const fresh = {
    profile: null,
    profiles: [],
    aliases: ['homebox'],
    ssh: null,
    selected: -1,
    pods: [],
    group: null,
    disabled: [228, 458],
  };
  const flow = (cmd, page, data = {}) => {
    const fields = sent(cmd);
    scene(page, { ...data, busy: true, last: cmd });
    scene(page, { ...data, last: cmd });
    return fields;
  };
  window.addEventListener('error', (e) => {
    info.error = e.message;
  });
  try {
    for (const width of [320, 380, 540, 705, 736, 916, 1080]) {
      root.style.width = width + 'px';
      scene(16, fresh);
      test('어떻게 시작할까요');
      assert(!root.querySelector('nav') && root.querySelectorAll('.choice').length === 2, 'two choices');
      click('Codex CLI 설치·로그인');
      assert(!Object.keys(sent(585)).length, 'first-use CLI takes no account data');
      scene(16, { ...fresh, busy: true, oauth: 2, deviceOAuth: 1 });
      test('브라우저 승인 대기');
      assert(
        main().innerText.includes('이 PC · Codex CLI') && !main().innerText.includes('Pod'),
        'Windows account',
      );
      assert(!main().innerText.includes('1455'), 'no sign-in port settings');
      scene(16, { ...fresh, windowsSigned: true });
      assert(!main().querySelector('[data-action="585"]'), 'existing Windows login retained');
      click('연결 파일로 시작');
      test('이 PC에 연결할 서버');
      assert(main().querySelector('input[type=password]'), 'password control');
      click(101);
      sent(101);
      scene(16, { ...fresh, fields: { ...seed.fields, 102: 'fixture.caveconn' } });
      test('이 PC에 연결할 서버');
      set(103, 'test-only');
      click(104);
      const imported = flow(104, 17);
      assert(imported[456] && imported[103] === 'test-only', 'Codex only');
      test('이 PC');
      assert(!root.innerText.includes('test-only'), 'secret');
      scene(17, { profile: { ...seed.profile, mode: 'server' }, windowsSigned: false });
      assert(
        main().querySelector('[data-action="585"]') && main().querySelector('[data-action="530"]'),
        'separate Pod and CLI accounts',
      );
      click('Pod 로그인');
      flow(530, 530);
      test('Codex OAuth 로그인');
      scene(17, { profile: { ...seed.profile, mode: 'forward' }, windowsSigned: false });
      assert(!main().innerText.includes('Pod 로그인'), 'no Pod login in forward mode');
      click(585);
      flow(585, 17, { windowsSigned: true, windowsVersion: '0.177.4' });
      assert(main().innerText.includes('0.177.4'), 'show the current local CLI version');
      assert(!main().querySelector('[data-action="585"]'), 'successful Windows login');
      click('요청 압축');
      assert(sent(108)[108] === false, 'compression off');
      scene(17);
      test('이 PC');
      click('실제 요청 검사');
      test('실제 모델');
      set(576, 'provider/model');
      click('실제 요청 검사…');
      assert(flow(513, 17)[576] === 'provider/model', 'explicit model');
      click('앱 선택');
      sent(19);
      scene(19);
      test('연결할 앱 선택');
      root.querySelector('#f572').click();
      click(111);
      assert(flow(111, 17)[572], 'Claude opt-in');
      test('이 PC');
      const chosen = [...main().querySelectorAll('button')].find((x) => x.textContent === '기기 설정');
      chosen.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
      scene(17, { passive: true, windowsSigned: true });
      assert(chosen.isConnected, 'poll while mouse held must preserve the button');
      chosen.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
      chosen.click();
      sent(19);
      scene(17, { passive: true });
      scene(19);
      test('기기 설정');
      assert(!main().innerText.includes('설치할 버전'), 'Windows version optional');
      click(490);
      assert(flow(490, 19)[488] === '', 'stable Windows update');
      main().querySelector('#f488').closest('details').open = true;
      set(488, '0.177.4');
      click(490);
      assert(flow(490, 19)[488] === '0.177.4', 'pinned Windows update');
      click(489);
      flow(489, 19);
      test('기기 설정');
      click('돌아가기');
      sent(7);
      scene(17);
      click('server');
      test('작업실 서버');
      click('서버 전환');
      sent(18);
      scene(18);
      test('서버 전환');
      click('전환 검토');
      assert(sent(106)[105] === 'laptop', 'profile name');
      scene(17);
      click('add');
      sent(12);
      scene(12);
      test('어떤 기기');
      click('이 PC의 WSL');
      flow(301, 12);
      test('연결할 기기');
      click('상태 확인');
      assert(flow(303, 12)[302].startsWith('WSL'), 'WSL target');
      test('Ubuntu');
      assert(main().innerText.includes('0.177.3'), 'show the remote CLI version');
      click(586);
      assert(sent(586)[302] === 'WSL · Ubuntu 24.04', 'device login target');
      scene(12, { busy: true, oauth: 2, deviceOAuth: 2 });
      test('브라우저 승인 대기');
      assert(
        main().innerText.includes('Ubuntu') && !main().innerText.includes('계정 풀'),
        'remote CLI login scope',
      );
      click('로그인 취소');
      sent(-1);
      scene(12, { failed: true });
      test('Ubuntu');
      click('기기 설정');
      assert(!main().innerText.includes('설치할 버전'), 'remote version optional');
      click(307);
      const update = flow(307, 12);
      assert(update[302] === 'WSL · Ubuntu 24.04' && update[305] === '', 'stable remote update');
      click('돌아가기');
      click('앱 연결');
      assert(flow(309, 12)[302] === 'WSL · Ubuntu 24.04', 'disconnect target');
      test('Ubuntu');
      click('실제 요청 검사');
      set(575, 'local/model');
      click('실제 요청 검사…');
      assert(flow(574, 12)[575] === 'local/model', 'probe');
      test('Ubuntu');
      click('add');
      sent(12);
      scene(12);
      click('다른 Linux PC');
      test('연결할 기기');
      set(302, 'user@host');
      click('설치 및 연결…');
      assert(flow(306, 12)[302] === 'user@host', 'SSH PC');
      test('user@host');
      click('상태 확인');
      const recovery = {
        host: 'user@host',
        account: 'user',
        device: 'linux-owner',
        pod: 'workshop',
        web: true,
        forward: true,
      };
      flow(303, 12, { recovery });
      test('기존 Linux 기기와 연결');
      assert(
        main().innerText.includes('linux-owner') && main().innerText.includes('웹 편집'),
        'original group and separate permissions',
      );
      click('이 PC를 같은 그룹에 추가…');
      assert(!Object.keys(sent(588)).length, 'no issuer or device supplied by the renderer');
      scene(12, { recovery });
      test('기존 Linux 기기와 연결');
      click(588);
      const freshGroup = {
        ...seed.profile,
        name: 'new-pc',
        recent: ['user@host'],
        remote: { 'user@host': { applied: true, verified: true, compression: true, version: '0.177.4' } },
      };
      flow(588, 12, { profile: freshGroup });
      test('user@host');
      assert(
        !main().querySelector('[data-action="588"]') && main().innerText.includes('0.177.4'),
        'show same Linux device on successful switch',
      );
      click('models');
      flow(568, 571);
      test('모델 및 동기화');
      const largeModel = {
        slug: 'gpt-6.3-astra',
        context: 872000,
        effectivePercent: 95,
        autoCompact: 784800,
      };
      const group = {
        ...seed.group,
        preference: { ...seed.group.preference, model: largeModel.slug },
        models: [largeModel],
      };
      scene(571, { group });
      const budget = [...main().querySelectorAll('details')].find((x) =>
        x.textContent.includes('자동 압축 기준'),
      );
      assert(budget, 'context details');
      budget.open = true;
      test('모델 및 동기화');
      for (const value of [872000, 828400, 784800])
        assert(budget.innerText.includes(value.toLocaleString('en-US')), 'context ' + value);
      budget.open = false;
      scene(571);
      click('기본 모델 선택');
      test('내 기본 모델 선택');
      set(561, 2);
      click('내 기본 모델 저장');
      assert(flow(564, 571)[561] === '2', 'selection');
      test('모델 및 동기화');
      click('자동 동기화');
      assert(flow(564, 571)[563] === false, 'sync off');
      click('지금 동기화');
      flow(565, 571);
      test('모델 및 동기화');
      main().querySelector('.compact .link')?.click();
      test('동기화');
      click('돌아가기');
      test('모델 및 동기화');
      click('pod');
      flow(530, 530);
      test('Pod 구성');
      scene(530, { upgrade: true, components: null });
      test('Pod 구성');
      assert(!main().querySelector('[data-action="534"]'), 'no OAuth on old cavectl');
      assert(main().querySelector('.main').dataset.action === '540', 'upgrade is the primary action');
      click('도구 갱신…');
      flow(540, 530, { components: null });
      assert(main().querySelector('.main').dataset.action === '533', 'check configuration after upgrade');
      click('구성 확인');
      flow(533, 530);
      click('Codex OAuth 로그인');
      test('Codex OAuth 로그인');
      assert(main().querySelector('.main').disabled, 'confirm ownership');
      assert(!root.querySelector('input[type=password]'), 'does not ask for password');
      root.querySelector('#f900').click();
      click('브라우저로 풀에 계정 추가');
      sent(534);
      scene(530, { busy: true, oauth: 1 });
      test('로그인 준비');
      scene(530, { busy: true, oauth: 2 });
      test('브라우저 승인 대기');
      click('로그인 취소');
      sent(-1);
      scene(530, { busy: true, oauth: 4 });
      test('취소 중');
      scene(530, { failed: true });
      test('Codex OAuth 로그인');
      root.querySelector('#f900').click();
      click(534);
      sent(534);
      scene(530, { busy: true, oauth: 3 });
      test('계정 등록 확인');
      assert(!root.innerText.includes('로그인 취소'), 'no interruption during exchange');
      const extra = { ...seed.components, poolReady: 1, poolTotal: 2, eligible: 1 };
      scene(530, { components: extra });
      test('Codex OAuth 로그인');
      assert(main().innerText.includes('1 / 2'), 'pool independent of main');
      root.querySelector('#f900').click();
      assert(!main().querySelector('[data-action="577"]').closest('details'), 'browser sign-in is visible');
      click('Pod 기본 계정 OAuth 로그인');
      sent(577);
      scene(530, { busy: true, oauth: 2 });
      test('브라우저 승인 대기');
      scene(530, { components: { ...extra, login: 'signed', account: 'recognized', eligible: 2 } });
      test('Codex OAuth 로그인');
      root.querySelector('#f900').click();
      assert(!main().querySelector('[data-action="577"]'), 'no main overwrite');
      click('돌아가기');
      test('Pod 구성');
      assert(main().innerText.includes('풀 모드'), 'pool label');
      scene(530, { components: { ...seed.components, mode: 'direct' } });
      click('Codex OAuth 로그인');
      test('Codex OAuth 로그인');
      click('풀 모드로 전환…');
      flow(579, 530);
      test('Codex OAuth 로그인');
      root.querySelector('#f900').click();
      main().querySelector('details').open = true;
      click(578);
      flow(578, 530);
      test('브라우저 승인');
      click(533);
      flow(533, 530);
      test('Pod 구성');
      scene(530, { pods: [{ ...seed.pods[0], forward: true }] });
      assert(!main().innerText.includes('Codex OAuth 로그인'), 'per-device login intact');
      scene(530);
      click('Codex OAuth 로그인');
      click('서버 연결 검사');
      flow(472, 29);
      test('연결 확인');
      click(530);
      flow(530, 530);
      click('업데이트 확인');
      test('업데이트 확인');
      click(536);
      sent(536);
      scene(24);
      test('업데이트 및 복구');
      assert(main().innerText.includes('현재 연결 유지'), 'normal update retains connections');
      assert(
        main().querySelector('[data-action="580"]').closest('details:not([open])'),
        'full recovery is separate',
      );
      set(205, 'localhost/fixture:next');
      click('백업 후 업데이트…');
      const receipt = '기존 공급자 2개와 공유 로컬 모델 연결 설정을 유지했습니다.';
      assert(flow(216, 29, { deployment: receipt })[205] === 'localhost/fixture:next', 'image choice');
      test('연결 확인');
      assert(main().innerText.includes(receipt), 'preserved connection receipt');
      assert(
        !main().querySelector('[data-action="573"]') && main().querySelector('[data-action="503"]'),
        'no new device enrollment prompt after image change',
      );
      scene(24);
      test('업데이트 및 복구');
      click('이전 이미지로 전환…');
      assert(!Object.keys(flow(217, 29)).length, 'image only');
      test('연결 확인');
      scene(24);
      test('업데이트 및 복구');
      main().querySelector('[data-action="580"]').closest('details').open = true;
      click('전체 복원…');
      assert(!Object.keys(flow(580, 29)).length, 'explicit state restore');
      test('연결 확인');
      click(530);
      flow(530, 530);
      click(537);
      sent(537);
      scene(531);
      test('공유 로컬');
      set(543, 'test-only');
      set(542, 'https://models.example.org/v1');
      assert(!document.getElementById('f543').value, 'clear old key');
      set(543, 'test');
      click(547);
      assert(flow(547, 531)[543] === 'test', 'shared key');
      test('공유 로컬');
      scene(21, { ...fresh, firstSetup: true });
      test('내 서버 준비');
      assert(!main().innerText.match(/포트|방화벽|설치 도구만 준비/), 'fresh server uses safe defaults');
      click('설치하고 이 PC 연결');
      assert(!Object.keys(sent(587)).length, 'initial enrollment has no renderer-provided defaults');
      for (let setupStage = 1; setupStage <= 5; setupStage++) {
        scene(21, {
          ...fresh,
          firstSetup: true,
          busy: true,
          setupStage,
          fields: { ...seed.fields, 11: '' },
        });
        test();
        assert(root.querySelectorAll('.steps .passed').length === setupStage, 'visible setup progress');
        assert(!main().querySelector('input,button'), 'automatic setup');
      }
      scene(17);
      test('이 PC');
      scene(20);
      test('내 서버 선택');
      click('이 PC 연결');
      assert(!Object.keys(flow(584, 17)).length, 'connect selected Pod without raw settings');
      scene(20, { pods: [{ ...seed.pods[0], active: false }] });
      assert(!main().querySelector('[data-action="584"]'), 'cannot connect stopped Pod');
      scene(22, fresh);
      test('개인 서버 만들기');
      assert(
        !main().innerText.match(/포트|방화벽/) && main().querySelector('#f240').value === 'opencodex',
        'ports collapsed, name prefilled',
      );
      click(583);
      const create = flow(583, 17);
      assert(
        create[225] === 'auto' &&
          create[514] === 'auto' &&
          create[517] &&
          !create[204] &&
          create[240] === 'opencodex',
        'quick setup defaults',
      );
      scene(22, { ...fresh, pods: [{ name: 'opencodex' }, { name: 'opencodex2' }] });
      assert(main().querySelector('#f240').value === 'opencodex3', 'choose unused Pod name');
      main().querySelector('details').open = true;
      main().querySelector('#f2250').click();
      set(514, '18999');
      set(204, 'device');
      click(583);
      const custom = flow(583, 17);
      assert(
        custom[225] === '' && custom[514] === '18999' && custom[204],
        'respect explicit setup choices',
      );
      scene(16, fresh);
      test('어떻게 시작');
      click('SSH로 내 서버 준비');
      sent(8);
      scene(8, fresh);
      test('SSH로 서버');
      set(201, 'lab');
      click('접속 확인');
      assert(flow(245, 21, fresh)[201] === 'lab', 'SSH');
      test('설치 환경');
      click(231);
      flow(231, 22, fresh);
      test('개인 서버 만들기');
      assert(
        root.querySelector('#f2250').checked && root.querySelector('#f517').checked,
        'automatic ports and web',
      );
      main().querySelector('details').open = true;
      click(212);
      const blocked = {
        online: true,
        canApply: true,
        state: 'dns',
        saved: 0,
        stale: false,
        domains: 'chatgpt.com, auth.openai.com',
      };
      const denied = { outbound: blocked, disabled: [510], failed: true };
      assert(flow(212, 30, denied)[225] === 'auto', 'auto port');
      test('Pod 외부 통신');
      assert(
        main().innerText.includes('DNS 조회 실패') && main().innerText.includes('Linux UFW'),
        'diagnosis and persistence',
      );
      assert(!main().querySelector('[data-action="510"]'), 'hide revoke when no rules');
      assert(main().querySelector('.main').dataset.action === '509', 'next step is explicit permission');
      click('지금은 건너뛰기 · 로컬 모델만 사용');
      flow(511, 29, denied);
      test('연결 확인');
      assert(main().querySelector('.main').dataset.action === '502', 'can resume egress review');
      click(502);
      flow(502, 30, denied);
      click('허용 후 재검사…');
      assert(
        !Object.keys(flow(509, 29, { outbound: { ...blocked, state: 'tls', saved: 3, canApply: false } }))
          .length,
        'no caller-selected addresses',
      );
      test('연결 확인');
      scene(30, { outbound: { ...blocked, state: 'https', saved: 3, stale: true } });
      test('Pod 외부 통신');
      assert(main().innerText.includes('규칙 갱신 후 재검사'), 'stale rule refresh');
      scene(30, {
        outbound: { ...blocked, state: 'https', canApply: false },
        disabled: [509, 510],
        ko: false,
      });
      test('Pod outbound');
      assert(!main().querySelector('[data-action="509"]'), 'no unavailable write');
      const renewable = { ...blocked, auto: 'off', canEnableAuto: true, canDisableAuto: false };
      const renewing = {
        ...renewable,
        state: 'tls',
        auto: 'on',
        saved: 3,
        canApply: false,
        canEnableAuto: false,
        canDisableAuto: true,
      };
      scene(30, { outbound: renewable, disabled: [510, 582], failed: true });
      test('Pod 외부 통신');
      assert(main().innerText.includes('5분마다'), 'automatic interval explained');
      assert(main().querySelector('.main').dataset.action === '581', 'offer automatic maintenance');
      assert(main().querySelector('[data-action="509"]'), 'fixed option is still available');
      assert(!main().querySelector('[data-action="582"]'), 'do not show stop when off');
      click('허용 및 자동 갱신…');
      assert(!Object.keys(flow(581, 29, { outbound: renewing })).length, 'no client-supplied auto scope');
      test('연결 확인');
      assert(main().innerText.includes('자동 갱신 켜짐'), 'saved state on connection page');
      click(502);
      flow(502, 30, { outbound: renewing, disabled: [509, 581] });
      test('Pod 외부 통신');
      assert(!main().querySelector('[data-action="581"]'), 'no duplicate enable');
      main().querySelector('details').open = true;
      test('Pod 외부 통신');
      click('자동 갱신 끄기…');
      assert(
        !Object.keys(flow(582, 29, { outbound: { ...renewing, auto: 'off' } })).length,
        'stop leaves rules',
      );
      scene(30, {
        outbound: { ...renewable, state: 'tls', saved: 3, canApply: false },
        disabled: [509, 582],
      });
      test('Pod 외부 통신');
      assert(main().innerText.includes('자동 갱신 켜기'), 'adopt existing manual rules');
      for (const mode of ['review', 'paused', 'conflict']) {
        scene(30, {
          outbound: {
            ...renewing,
            auto: mode,
            canEnableAuto: mode !== 'conflict',
            canDisableAuto: mode !== 'conflict',
          },
          disabled: mode === 'conflict' ? [509, 510, 581, 582] : [509],
          ko: mode !== 'paused',
        });
        test();
        assert(
          !!main().querySelector('[data-action="581"]') === (mode !== 'conflict'),
          'no auto writes on conflict',
        );
      }
      scene(30, {
        outbound: { ...renewing, state: 'https', stale: true, canApply: true, canEnableAuto: true },
        disabled: [509],
      });
      test('Pod 외부 통신');
      assert(main().innerText.includes('지금 갱신'), 'refresh without changing policy');
      scene(29, { outbound: { ...renewing, stale: true, canApply: true } });
      test('연결 확인');
      assert(
        main().innerText.includes('자동 갱신 대기') && !main().innerText.includes('허용 범위 검토'),
        'approved IP change does not require re-consent',
      );
      scene(29);
      test('연결 확인');
      click('이 PC 바로 연결…');
      flow(573, 17);
      test('이 PC');
      scene(20);
      test('내 서버 선택');
      main().querySelector('button.device').click();
      assert(sent(7001)[202] === '작업실 서버', 'select pod');
      scene(20);
      test('내 서버 선택');
      for (const page of [16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 28, 29, 30, 530, 531, 571]) {
        scene(page);
        test();
        scene(page, { ko: false });
        test();
      }
      scene(17, {
        profile: {
          ...seed.profile,
          url: 'https://a.' + 'verylong'.repeat(20) + '.invalid:18181',
          recent: ['user@' + 'abcdefghij'.repeat(24)],
        },
      });
      test('이 PC');
    }
  } catch (e) {
    info.error = e.message;
  }
  const pre = document.createElement('pre');
  pre.id = 'completed';
  pre.textContent = JSON.stringify(info);
  document.body.append(pre);
})();
