// The UI is bundled with ControlRoom. Only native receipts populate this view.
(() => {
  'use strict';
  const root = document.getElementById('root');
  let s = null,
    sub = '',
    target = '',
    pending = null,
    busy = false,
    displayedProfile = '',
    modelPage = 0;
  let showReport = false,
    previous = '',
    lastCheck = '',
    checkedModel = '';
  const t = (ko, en) => (s.ko ? ko : en);
  const field = (id) => s.fields[String(id)] || '';
  const flag = (id) => !!s.checked[String(id)];
  const disabled = (id) => s.disabled.includes(id);
  const value = (id) => document.getElementById('f' + id)?.value?.trim() || '';
  const secret = (id) => document.getElementById('f' + id)?.value || '';
  const tick = (id) => !!document.getElementById('f' + id)?.checked;
  const n = (tag, cls, ...kids) => {
    const out = document.createElement(tag);
    if (cls) out.className = cls;
    for (const x of kids) if (x != null && x !== false) out.append(x);
    return out;
  };
  const append = (el, ...kids) => el.append(...kids.filter((x) => x != null && x !== false));
  const div = (cls, ...kids) => n('div', cls, ...kids);
  const hint = (x) => n('span', 'hint', x);
  const pair = (title, note) => div('pair', n('strong', '', title), note ? hint(note) : null);
  const head = (label, title, last) =>
    div('head', div('pair', n('span', 'eyebrow', label), n('h2', '', title)), last);
  const row = (title, note, last) =>
    div('row', pair(title, note), typeof last === 'string' ? n('span', 'value', last) : last);
  const box = (title, note, cls = '') =>
    div('notice ' + cls, n('strong', '', title), note ? n('span', '', note) : null);
  const buttons = (...items) => div('buttons', ...items);
  const inline = (...items) => div('inline', ...items);
  const status = (label, ok = true) => n('span', 'status ' + (ok ? '' : 'warn'), label);
  const section = (title, body, open = false) => {
    const item = n('details', '', n('summary', '', title), body);
    item.open = open;
    return item;
  };
  const separator = () => div('line');
  const main = (title) => n('h3', '', title);
  const tag = (title) => n('span', 'stamp', title);
  const count = (x) => (Number.isFinite(x) ? x.toLocaleString(s.ko ? 'ko-KR' : 'en-US') : '—');
  const pod = () => s.pods[s.selected] || null;
  const sys = () =>
    s.pods.find((p) => p.endpoint === s.profile?.url)?.name ||
    s.profile?.url?.replace(/^https:\/\//, '') ||
    pod()?.name ||
    t('서버 선택', 'Select server');
  const username = () => [s.ssh?.host, pod()?.name].filter(Boolean).join('   /   ') || field(14);
  const labelOf = (address) => address.replace(/^WSL · /, '');
  const kind = (address) => (!address ? 'PC' : address.startsWith('WSL · ') ? 'WSL' : 'SSH');
  const remote = () => s.profile?.remote?.[target] || null;
  const report = () => (s.profile?.applied ? t('사용 중', 'Connected') : t('연결 꺼짐', 'Off'));
  const modelLabel = (id, info) =>
    [
      id || t('Codex 기본값', 'Codex default'),
      info?.context ? count(info.context) + t(' 토큰', ' tokens') : '',
      info?.reasoning ? t('추론 ', 'Reasoning ') + info.reasoning : '',
    ]
      .filter(Boolean)
      .join(' · ');

  function show(next) {
    sub = next;
    showReport = false;
    render();
  }
  function send(cmd, fields = {}, next = '') {
    if (busy || s.busy || pending) return;
    pending = { cmd, next, fromSub: sub, target };
    const wire = JSON.stringify({ page: s.page, epoch: s.epoch, cmd, fields });
    document.querySelectorAll('input[type=password]').forEach((input) => (input.value = ''));
    window.ipc.postMessage(wire);
  }
  function btn(title, handler, cls = '', blocked = false, id = '') {
    const b = n('button', cls, title);
    b.type = 'button';
    b.disabled = blocked;
    if (id) b.dataset.action = String(id);
    b.addEventListener('click', handler);
    return b;
  }
  function act(title, cmd, cls = '', fields = () => ({}), next = '', blocked = disabled(cmd)) {
    return btn(title, () => send(cmd, fields(), next), cls, blocked, cmd);
  }
  const back = (go, title = t('돌아가기', 'Back')) => btn(title, go);
  function choice(mark, title, note, fn) {
    const b = btn('', fn, 'choice');
    b.replaceChildren(n('span', 'badge', mark), pair(title, note));
    return b;
  }
  function toggle(title, on, fn, locked = false) {
    const b = btn(on ? t('켜짐', 'On') : t('꺼짐', 'Off'), fn, 'switch', locked);
    b.prepend(n('span', 'track'));
    b.setAttribute('role', 'switch');
    b.setAttribute('aria-label', title);
    b.setAttribute('aria-checked', String(on));
    return b;
  }
  function input(label, id, hintText = '', initial = '', type = 'text') {
    const el = n('input');
    el.id = 'f' + id;
    el.type = type;
    el.placeholder = hintText;
    el.autocomplete = type === 'password' ? 'new-password' : 'off';
    el.spellcheck = false;
    if (type !== 'password') el.value = initial || '';
    if ([576, 575, 538, 544].includes(id)) el.maxLength = 128;
    if (id === 543) el.maxLength = 4096;
    return n('label', 'field', label, el);
  }
  function check(label, id, on = false, lock = false) {
    const el = n('input');
    el.id = 'f' + id;
    el.type = 'checkbox';
    el.checked = on;
    el.disabled = lock;
    return n('label', 'check', el, label);
  }
  function select(label, id, options, initial = '') {
    const el = n('select');
    el.id = 'f' + id;
    for (const [key, name] of options) {
      const o = n('option', '', name);
      o.value = String(key);
      el.append(o);
    }
    el.value = String(initial);
    return n('label', 'field', label, el);
  }
  function suggest(label, id, placeholder, initial, options) {
    const f = input(label, id, placeholder, initial);
    const list = n('datalist');
    list.id = 'choices' + id;
    f.querySelector('input').setAttribute('list', list.id);
    for (const v of options) {
      const opt = n('option');
      opt.value = v;
      list.append(opt);
    }
    f.append(list);
    return f;
  }
  function steps(number, title) {
    return div(
      '',
      head(number + ' / 4  ·  ' + t('내 서버 준비', 'Personal server setup'), title),
      div('steps', ...[1, 2, 3, 4].map((i) => n('span', i <= number ? 'passed' : ''))),
    );
  }
  function local() {
    target = '';
    send(7);
  }
  function server() {
    show('server');
  }
  function seeDevice(address) {
    target = address;
    if (!address) {
      local();
      return;
    }
    if (s.page === 12) {
      show('remote');
      return;
    }
    send(12, {}, 'remote');
  }
  function openModels() {
    send(568);
  }
  function dashboard() {
    return disabled(458)
      ? hint(t('웹 편집 권한 필요', 'Web access needed'))
      : act(t('OpenCodex 열기 ↗', 'Open OpenCodex ↗'), 458, 'flat');
  }
  function nav() {
    const rail = n('nav', 'rail', n('strong', 'rail-title', t('내 기기', 'My devices')));
    rail.setAttribute('aria-label', t('내 기기 목록', 'My devices'));
    const addDevice = (address, title, note, selected) => {
      const b = btn('', () => seeDevice(address), 'device');
      b.replaceChildren(n('span', 'badge', kind(address)), pair(title, note));
      if (selected) b.setAttribute('aria-current', 'page');
      rail.append(b);
    };
    if (s.profile) {
      addDevice('', t('이 PC', 'This PC'), report(), [17, 19].includes(s.page));
      for (const name of s.profile.recent) {
        const d = s.profile.remote[name];
        const label = !d
          ? t('상태 확인 필요', 'Check status')
          : d.verified
            ? t('사용 중', 'Connected')
            : d.applied
              ? t('점검 필요', 'Check connection')
              : t('연결 꺼짐', 'Off');
        addDevice(name, labelOf(name), label, s.page === 12 && name === target);
      }
      rail.append(
        btn(
          t('＋ 기기 추가', '＋ Add a device'),
          () => {
            target = '';
            send(12, {}, 'add');
          },
          'add',
          false,
          'add',
        ),
      );
    } else rail.append(act(t('이 PC 연결', 'Connect this PC'), 7, 'add'));
    const models = btn(t('모델 및 동기화', 'Models & sync'), openModels, '', !s.profile, 'models');
    const podLink = btn(t('Pod 구성 및 업데이트', 'Pod & updates'), () => send(530), '', false, 'pod');
    if ([571, 27].includes(s.page)) models.setAttribute('aria-current', 'page');
    if (s.page === 530) podLink.setAttribute('aria-current', 'page');
    rail.append(div('group', models, podLink));
    return rail;
  }
  function welcome(m) {
    append(
      m,
      head(t('처음 사용', 'First use'), t('어떻게 시작할까요?', 'How would you like to start?')),
      div(
        '',
        choice(
          t('파일', 'File'),
          t('연결 파일로 시작', 'Use a connection file'),
          t('이미 받은 .caveconn 파일로 이 PC를 연결합니다.', 'Connect this PC using a .caveconn file.'),
          () => show('file'),
        ),
        choice(
          'SSH',
          t('SSH로 내 서버 준비', 'Set up my server via SSH'),
          t(
            'Linux 서버에 접속해 기존 Pod를 찾거나 새로 설치합니다.',
            'Find an existing Pod or install one on your Linux server.',
          ),
          () => send(8),
        ),
      ),
      s.windowsSigned === true
        ? status(t('Codex CLI 로그인됨', 'Codex CLI signed in'))
        : buttons(act(t('Codex CLI 설치·로그인', 'Install / sign in to Codex CLI'), 585, 'link')),
    );
    if (s.profiles.length)
      append(m, buttons(act(t('저장된 연결 선택', 'Choose a saved connection'), 18, 'link')));
  }
  function filePage(m) {
    append(
      m,
      head(t('연결 파일', 'Connection file'), t('이 PC에 연결할 서버 확인', 'Connect this PC')),
      row(
        t('연결 파일', 'Connection file'),
        field(102) || t('발급받은 .caveconn 파일을 선택하세요.', 'Choose the .caveconn file you received.'),
        act(t('파일 선택…', 'Browse…'), 101, '', () => ({}), 'file'),
      ),
      input(t('파일 암호', 'File password'), 103, t('설정한 경우에만 입력', 'Only if set'), '', 'password'),
      check(t('Claude도 함께 연결', 'Also connect Claude'), 456, false),
      buttons(
        back(() => (s.profile ? send(18) : show(''))),
        act(
          t('이 PC 연결', 'Connect this PC'),
          104,
          'main',
          () => ({ 102: field(102), 103: secret(103), 456: !tick(456) }),
          'file',
          !field(102),
        ),
      ),
    );
  }
  function serverPage(m) {
    const p = s.profile;
    append(m, head(t('연결 중인 서버', 'Current server'), sys(), back(local)), separator());
    if (p) {
      append(
        m,
        row(
          t('이 서버의 내 기기', 'My devices'),
          p.mode === 'forward'
            ? t('각 기기에 로그인한 계정 사용', 'Per-device authentication')
            : t('서버에 등록한 계정 사용', 'Pod authentication'),
          p.name,
        ),
        row(
          t('이 PC의 연결', 'Connection on this PC'),
          t('다른 기기의 서버는 유지합니다.', 'Other devices stay on their current server.'),
          act(t('서버 전환', 'Switch server'), 18),
        ),
      );
    }
    append(
      m,
      row(
        t('내 서버 준비', 'My server'),
        t('기존 서버 찾기 또는 새로 설치', 'Find or install a Pod.'),
        act(t('SSH로 시작', 'Connect via SSH'), 8),
      ),
      row(
        t('내 Pod', 'My Pods'),
        s.ssh
          ? s.ssh.host
          : t('SSH 연결 후 내 Pod를 선택할 수 있습니다.', 'Connect over SSH to view your Pods.'),
        act(t('Pod 목록', 'My Pods'), 20),
      ),
      row(
        t('Pod 구성 및 업데이트', 'Pod & updates'),
        t('로그인과 공유 모델 연결, 업데이트, 복구', 'Login, shared models, updates and recovery'),
        act(t('구성 확인', 'Check configuration'), 530),
      ),
    );
    if (p) append(m, buttons(dashboard()));
  }
  function saved(m) {
    append(
      m,
      head(t('이 PC', 'This PC'), t('서버 전환', 'Switch server'), back(local)),
      hint(
        t(
          '현재 연결된 앱만 복원하고 선택한 서버에 다시 연결합니다. 다른 기기의 설정은 유지합니다.',
          'Restore managed apps on this PC, then apply the selected profile.',
        ),
      ),
    );
    for (const name of s.profiles) {
      const on = s.profile?.name === name;
      append(
        m,
        row(
          name,
          on ? s.profile.url : t('저장된 연결', 'Saved connection'),
          inline(
            on
              ? status(t('사용 중', 'Active'))
              : act(t('전환 검토', 'Switch…'), 106, '', () => ({ 105: name })),
            act(t('삭제…', 'Remove…'), 107, 'flat danger', () => ({ 105: name })),
          ),
        ),
      );
    }
    append(
      m,
      buttons(
        act(t('새 연결 파일', 'New file'), 124, 'main', () => ({}), 'file'),
        act(t('SSH로 준비', 'Use SSH'), 8),
      ),
    );
  }
  function goBack() {
    if (sub === 'tools' && s.page === 19) local();
    else if (sub === 'probe' || sub === 'tools') show(s.page === 12 ? 'remote' : '');
    else if (sub === 'choice' || sub === 'device-sync' || sub === 'status-detail') show('');
    else if (sub === 'wsl' || sub === 'ssh-pc') show('add');
    else if (sub === 'settings' || sub === 'server') show('');
    else local();
  }
  function appSettings(m) {
    const p = s.profile;
    append(
      m,
      head(t('이 PC', 'This PC'), t('연결할 앱 선택', 'Choose apps'), back(local)),
      row('Codex', p?.url || '', status(t('기본 연결', 'Default'))),
      check(t('Claude도 함께 연결', 'Also connect Claude'), 572, flag(572)),
      hint(
        t(
          '선택을 해제하면 Claude의 원래 설정을 복원합니다.',
          'Clearing this option restores the previous Claude settings.',
        ),
      ),
      buttons(act(t('변경 내용 확인', 'Review changes'), 111, 'main', () => ({ 572: tick(572) }))),
    );
  }
  function tools(m) {
    const localPC = s.page !== 12;
    const remoteName = localPC ? t('이 PC', 'This PC') : labelOf(target);
    append(
      m,
      head(remoteName, t('기기 설정', 'Device settings'), back(goBack)),
      separator(),
      row(
        'Codex CLI',
        localPC
          ? s.windowsVersion ||
              t('Windows의 기존 설치 경로를 확인합니다.', 'Check the current Windows CLI.')
          : remote()?.version || t('선택한 기기에서만 실행합니다.', 'Only on this device.'),
        localPC
          ? act(t('버전 확인', 'Check version'), 489, '', () => ({}), 'tools')
          : act(t('상태 확인', 'Check status'), 303, '', () => ({ 302: target }), 'tools'),
      ),
      section(
        t('특정 버전 선택', 'Choose a specific version'),
        input(
          t('설치할 버전', 'Version'),
          localPC ? 488 : 305,
          t('빈칸은 최신 안정 버전', 'Blank for the latest stable version'),
        ),
      ),
      buttons(
        localPC
          ? act(
              t('CLI 설치 및 업데이트…', 'Install / update CLI…'),
              490,
              '',
              () => ({ 488: value(488) }),
              'tools',
            )
          : act(
              t('CLI 업데이트…', 'Update CLI…'),
              307,
              '',
              () => ({ 302: target, 305: value(305) }),
              'tools',
            ),
      ),
      row(
        t('모델 목록', 'Model catalog'),
        t('이 기기의 설정과 목록을 갱신합니다.', 'Update catalog and settings on this device.'),
        localPC
          ? act(t('동기화', 'Sync'), 459, 'link', () => ({}), 'tools')
          : act(t('동기화', 'Sync'), 304, 'link', () => ({ 302: target }), 'tools'),
      ),
    );
    if (localPC) {
      append(
        m,
        row(
          t('브리지', 'Bridge'),
          field(9),
          act(t('다시 연결', 'Reconnect'), 110, 'link', () => ({}), 'tools'),
        ),
        row(
          t('로그인할 때 시작', 'Start at sign-in'),
          t('Windows 로그인 시 브리지 실행', 'Start Bridge when signing in to Windows'),
          toggle(t('로그인할 때 시작', 'Start at sign-in'), flag(109), () =>
            send(109, { 109: !flag(109) }, 'tools'),
          ),
        ),
        section(
          t('데스크톱 앱 다시 열기', 'Restart desktop apps'),
          div(
            '',
            check('Codex', 114, true),
            check('Claude Desktop', 115, false),
            buttons(
              act(
                t('선택한 앱 다시 시작…', 'Restart selected apps…'),
                116,
                '',
                () => ({ 114: tick(114), 115: tick(115) }),
                'tools',
              ),
            ),
          ),
        ),
        buttons(
          act(t('앱 선택', 'Choose apps'), 19),
          act(t('기존 설정 복원…', 'Restore settings…'), 113, 'danger'),
        ),
      );
    } else {
      append(
        m,
        row(
          t('기기 등록', 'Device'),
          target,
          act(
            t('설치 및 연결…', 'Install and link…'),
            306,
            '',
            () => ({ 302: target, 305: value(305) }),
            'remote',
          ),
        ),
      );
    }
  }

  function home(m) {
    const p = s.profile,
      other = s.page === 12;
    const d = other ? remote() : p;
    const name = other ? labelOf(target) : t('이 PC', 'This PC');
    const applied = !!d?.applied,
      online = other ? d?.verified : p?.online;
    const note = online
      ? t('서버 연결 정상', 'Connected')
      : other
        ? t('상태 확인 필요', 'Check status')
        : field(9);
    append(
      m,
      head((other ? kind(target) : 'Windows') + '  /  ' + sys(), name, status(note, !!online)),
      separator(),
    );
    if (!p) {
      append(
        m,
        box(t('연결 전', 'Not connected'), field(11)),
        buttons(act(t('이 PC 연결', 'Connect this PC'), 7, 'main')),
      );
      return;
    }
    if (other && !d) {
      append(
        m,
        row(
          t('기기 상태', 'Device status'),
          t('직접 확인할 때만 대상 기기에 접속합니다.', 'Connect only when you request a check.'),
          act(t('상태 확인', 'Check status'), 303, 'main', () => ({ 302: target }), 'remote'),
        ),
        row(
          t('처음 연결', 'Initial connection'),
          'Codex · Caveman',
          act(
            t('설치 및 연결', 'Install and link'),
            306,
            'link',
            () => ({ 302: target, 305: '' }),
            'remote',
          ),
        ),
      );
    } else {
      const connect = () => {
        if (other) send(applied ? 309 : 308, { 302: target }, 'remote');
        else if (applied) send(113);
        else send(19);
      };
      const apps = other ? 'Codex' : p.claude ? 'Codex · Claude' : 'Codex';
      const signed = other ? d?.cli_signed : s.windowsSigned;
      append(
        m,
        row(
          t('앱 연결', 'App connection'),
          applied ? apps + t(' 설정 적용됨', ' configured') : t('원래 설정 사용 중', 'Original settings'),
          inline(
            !other && applied ? act(t('앱 선택', 'Choose apps'), 19, 'flat') : null,
            toggle(t('앱 연결', 'App connection'), applied, connect),
          ),
        ),
      );
      if (!online && !other) {
        append(
          m,
          box(field(9), field(121), 'attention'),
          buttons(act(field(120) || t('다시 확인', 'Check again'), 120, 'main')),
        );
      }
      append(
        m,
        row(
          t('기기 Codex CLI', 'Device Codex CLI'),
          [
            other ? labelOf(target) : t('이 Windows PC', 'This Windows PC'),
            other ? d?.version : s.windowsVersion,
          ]
            .filter(Boolean)
            .join(' · '),
          signed === true
            ? status(t('로그인됨', 'Signed in'))
            : act(
                t('Codex CLI 로그인', 'Sign in to Codex CLI'),
                other ? 586 : 585,
                p.mode === 'forward' ? 'main' : 'link',
                () => (other ? { 302: target } : {}),
                other ? 'remote' : '',
              ),
        ),
      );
      if (!other && p.mode === 'server' && applied)
        append(
          m,
          row(
            t('Pod 계정', 'Pod account'),
            t('OpenCodex 계정 풀', 'OpenCodex account pool'),
            act(t('Pod 로그인', 'Pod sign-in'), 530, 'link', () => ({}), 'login'),
          ),
        );
      if (applied) {
        append(
          m,
          row(
            t('요청 압축', 'Request compression'),
            t('이 기기에만 적용', 'Only on this device'),
            toggle(t('요청 압축', 'Request compression'), !!d?.compression, () => {
              if (other) send(d.compression ? 311 : 310, { 302: target }, 'remote');
              else send(108, { 108: !d.compression });
            }),
          ),
          row(
            t('내 기본 모델', 'My default model'),
            other
              ? t('기기별 설정 반영 상태 확인', 'Check device sync status')
              : modelLabel(p.model, p.metadata),
            btn(t('기기별 상태', 'Device status'), openModels, 'link'),
          ),
          row(
            t('모델 응답', 'Model response'),
            'openai  ·  ' +
              (other
                ? d.response
                  ? t('응답 확인', 'Verified')
                  : t('검사 전', 'Not tested')
                : lastCheck && lastCheck === profileKey()
                  ? t('응답 확인', 'Verified') + ' · ' + checkedModel
                  : t('아직 검사하지 않음', 'Not tested')),
            btn(t('실제 요청 검사', 'Test response'), () => show('probe'), 'main'),
          ),
        );
      } else
        append(
          m,
          box(
            t('이 기기의 연결이 꺼져 있습니다', 'This device is disconnected'),
            t(
              '기기 등록과 Codex 설치는 유지됩니다.',
              'The device remains registered and Codex stays installed.',
            ),
          ),
        );
    }
    append(
      m,
      div(
        'two',
        btn(
          t('기기 설정', 'Device settings'),
          () => (other ? show('tools') : send(19, {}, 'tools')),
          'link',
        ),
        other
          ? d
            ? act(t('상태 다시 확인', 'Refresh status'), 303, 'flat', () => ({ 302: target }), 'remote')
            : null
          : dashboard(),
      ),
      section(
        t('연결 정보', 'Connection details'),
        div(
          'compact',
          row(t('서버 주소', 'Endpoint'), 'HTTPS', p.url),
          p.web ? row(t('OpenCodex 웹 포트', 'Web port'), '', String(p.web)) : null,
          row(
            t('로컬 브리지', 'Local bridge'),
            other ? target : p.name,
            d?.port || d?.local ? '127.0.0.1:' + (d.port || d.local) : '—',
          ),
          row(
            t('인증 방식', 'Authentication'),
            '',
            p.mode === 'forward' ? t('기기별 인증 전달', 'Per device') : t('개인 Pod', 'Personal Pod'),
          ),
          other
            ? hint(t('상태는 마지막 확인 시점의 값입니다.', 'Last checked values.'))
            : hint(t('저장된 연결을 사용합니다.', 'Using this PC’s saved profile.')),
        ),
      ),
    );
  }
  function requestPage(m) {
    const other = s.page === 12,
      id = other ? 575 : 576,
      p = s.profile;
    append(
      m,
      head(
        (other ? labelOf(target) : t('이 PC', 'This PC')) + ' · ' + sys(),
        t('실제 모델 응답을 확인할까요?', 'Test a real model response?'),
        back(goBack),
      ),
      row('Codex CLI', t('모델 요청 한 건 · 실제 응답 확인', 'One request, verified answer'), 'openai'),
      row(
        t('인증 위치', 'Authentication'),
        '',
        p.mode === 'forward'
          ? t('기기 계정 인증을 Pod에 전달', 'Device credentials forwarded to Pod')
          : t('개인 Pod 계정', 'Personal Pod'),
      ),
      input(t('검사할 모델 ID', 'Model ID'), id, 'caveman-local/model-id', p.model || ''),
      box(
        t('모델 사용량이나 비용이 발생할 수 있습니다', 'Usage or charges may apply'),
        t(
          '기존 설정은 유지하고 지정한 모델만 검사합니다.',
          'Test the selected model without changing app settings.',
        ),
        'attention',
      ),
    );
    const b = btn(
      t('실제 요청 검사…', 'Test response…'),
      () => {
        const model = value(id);
        if (!model) return;
        checkedModel = model;
        lastCheck = '';
        if (other) send(574, { 302: target, 575: model }, 'remote');
        else send(513, { 576: model }, '');
      },
      'main',
    );
    append(m, buttons(b));
    const el = m.querySelector('input');
    el.addEventListener('input', () => (b.disabled = !el.value.trim()));
    b.disabled = !el.value.trim();
  }
  function addDevice(m) {
    append(
      m,
      head(sys(), t('어떤 기기를 추가할까요?', 'Add a device'), back(local)),
      div(
        '',
        choice(
          'WSL',
          t('이 PC의 WSL', 'WSL on this PC'),
          t('설치된 Linux 배포판에서 선택', 'Select an installed distribution.'),
          () => send(301, {}, 'wsl'),
        ),
        choice(
          'SSH',
          t('다른 Linux PC', 'Another Linux PC'),
          t('본인의 SSH 계정으로 접속', 'Use your own SSH account.'),
          () => show('ssh-pc'),
        ),
        choice(
          'PC',
          t('다른 Windows PC에서 사용', 'Another Windows PC'),
          t('새 기기용 연결 파일 발급', 'Issue a new connection file.'),
          () => send(25),
        ),
      ),
      hint(t('WSL과 Linux는 한 목록에서 관리합니다.', 'Manage WSL and Linux from the same list.')),
    );
  }
  function groupRecovery(m) {
    const r = s.recovery;
    if (!r || r.host !== target) {
      addDevice(m);
      return;
    }
    append(
      m,
      head(
        r.pod,
        t('기존 Linux 기기와 연결', 'Link an existing Linux device'),
        back(() => show('add')),
      ),
      row(t('Linux 계정', 'Linux account'), r.host, r.account),
      row(t('이미 연결된 기기', 'Registered device'), r.device, status(t('등록됨', 'Registered'))),
      box(
        t('이 PC와 사용자 그룹이 다릅니다', 'Different user groups'),
        t(
          '내 기기라면 이 Windows PC를 Linux 기기의 그룹에 추가하세요. 기기 목록과 모델 설정을 함께 관리할 수 있습니다.',
          'If both devices are yours, join this Windows PC to the Linux group to manage the devices and model settings together.',
        ),
      ),
      hint(
        t(
          'Linux 설정과 로그인은 유지됩니다. 기존 Windows 등록은 저장된 연결에 남습니다.',
          'Linux settings and sign-in stay in place. The previous Windows profile remains saved.',
        ),
      ),
      r.web
        ? hint(
            t(
              '웹 편집 권한은 기존 프로필에 남습니다.',
              'Dashboard editing stays on your previous profile.',
            ),
          )
        : null,
      buttons(
        btn(
          t('다른 계정 선택', 'Change login'),
          () => {
            target = '';
            show('ssh-pc');
          },
          'flat',
        ),
        act(
          t('이 PC를 같은 그룹에 추가…', 'Join this PC to the group…'),
          588,
          'main',
          () => ({}),
          'remote',
          disabled(303),
        ),
      ),
    );
  }
  function newDevice(m) {
    const wsl = sub === 'wsl',
      choices = s.targets.filter((x) => x.startsWith('WSL · '));
    append(
      m,
      head(
        sys(),
        t('연결할 기기', 'Connect a device'),
        back(() => show('add')),
      ),
    );
    if (wsl && !choices.length) {
      append(
        m,
        box(
          t('WSL 배포판을 확인하세요', 'Check installed distributions'),
          t('이 PC에서 사용할 수 있는 배포판이 없습니다.', 'No available distributions found.'),
        ),
        buttons(act(t('WSL 다시 찾기', 'Find WSL'), 301, '', () => ({}), 'wsl')),
      );
      return;
    }
    append(
      m,
      wsl
        ? select(
            t('배포판', 'Distribution'),
            302,
            choices.map((c) => [c, labelOf(c)]),
            choices[0],
          )
        : suggest(t('SSH 별칭 또는 접속 주소', 'SSH host or alias'), 302, 'user@host', '', s.aliases),
      section(
        t('고급 설정', 'Advanced settings'),
        input(
          t('Codex CLI 버전 · 선택', 'Codex CLI version · optional'),
          305,
          t('기존 또는 동봉 버전', 'Installed or bundled version'),
        ),
      ),
    );
    function call(cmd) {
      const address = value(302);
      if (!address) return;
      target = address;
      send(cmd, { 302: address, 305: value(305) }, 'remote');
    }
    const inspect = btn(t('상태 확인', 'Check status'), () => call(303));
    const next = btn(t('설치 및 연결…', 'Install and link…'), () => call(306), 'main');
    append(m, buttons(inspect, next));
    const valid = () => {
      inspect.disabled = next.disabled = !m.querySelector('#f302').value.trim();
    };
    m.querySelector('#f302').addEventListener('input', valid);
    valid();
  }
  function models(m) {
    const g = s.group,
      pref = g?.preference,
      chosen = pref?.model;
    const available = g?.models || [],
      devices = g?.devices || [],
      selected = available.find((i) => i.slug === chosen);
    const fields = () => ({
      561: String(chosen ? available.findIndex((x) => x.slug === chosen) + 1 : 0),
      563: !!pref?.automatic,
    });
    const valid = !!g && (!chosen || !!selected);
    const open = disabled(458)
      ? hint(t('원본 웹 연결 필요', 'Web access needed'))
      : act(t('모델 설정 변경 ↗', 'Edit models ↗'), 458);
    append(
      m,
      head(
        sys() + ' · OpenCodex',
        t('모델 및 동기화', 'Models & sync'),
        g
          ? act(t('지금 동기화', 'Sync now'), 565, 'main', fields, '', !valid || disabled(565))
          : act(t('목록 다시 확인', 'Reload models'), 560, 'main'),
      ),
    );
    if (!g) {
      append(
        m,
        box(
          s.busy ? t('불러오는 중', 'Loading') : t('기기 그룹 확인 필요', 'Check your device group'),
          field(11),
          s.failed ? 'attention' : '',
        ),
        row(
          t('모델 설정', 'Model settings'),
          t('사용 여부, 컨텍스트 크기, 추론 강도', 'Availability, context size and reasoning'),
          open,
        ),
        row(t('이 PC', 'This PC'), field(462), act(t('목록만 갱신', 'Refresh catalog'), 459)),
      );
    } else {
      const entries = div('compact scrollarea');
      for (const rowItem of available)
        entries.append(
          row(
            rowItem.slug,
            rowItem.reasoning ? t('추론 ', 'Reasoning ') + rowItem.reasoning : '',
            rowItem.context ? count(rowItem.context) + t(' 토큰', ' tokens') : '—',
          ),
        );
      append(
        m,
        div(
          'panel',
          div(
            'svline',
            pair(
              t('사용 모델 ', 'Available models ') + available.length + t('개', ''),
              t(
                '서버 공통 · 사용 여부, 컨텍스트 크기, 추론 강도',
                'Server · availability, context and reasoning',
              ),
            ),
            open,
          ),
          section(t('모델별 사용 여부와 반영값', 'Model details'), entries),
          row(
            t('내 기본 모델', 'My default model'),
            modelLabel(chosen || s.profile?.model, selected),
            btn(t('기본 모델 선택', 'Choose model'), () => show('choice'), 'link'),
          ),
          selected?.context && selected?.effectivePercent && selected?.autoCompact
            ? contextDetails(selected)
            : null,
          row(
            t('자동 동기화', 'Automatic sync'),
            t('원본 웹의 변경 사항을 내 기기에 반영', 'Apply changes to my devices'),
            toggle(
              t('자동 동기화', 'Automatic sync'),
              !!pref.automatic,
              () => send(564, { ...fields(), 563: !pref.automatic }),
              !valid,
            ),
          ),
        ),
        !valid
          ? box(
              t('선택한 모델을 사용할 수 없습니다.', 'Selected model unavailable.'),
              t('직접 대체 모델을 선택해 주세요.', 'Please choose an available model.'),
              'attention',
            )
          : null,
      );
      const applied = devices.filter((d) => d.state === 'applied').length;
      append(
        m,
        div(
          'svline',
          main(t('내 기기별 상태', 'My device status')),
          tag(applied + ' / ' + devices.length + t('대 파일 반영 확인', ' files confirmed')),
        ),
      );
      const list = div('compact');
      devices.forEach((d, i) => {
        const device = d.current ? t('이 PC', 'This PC') : d.device;
        const platform = d.current
          ? 'Windows'
          : d.device.startsWith('pcw')
            ? 'WSL'
            : d.device.startsWith('pcl')
              ? 'Linux'
              : t('등록 기기', 'Registered device');
        list.append(
          row(
            device,
            platform + ' · ' + t('설정 ', 'Revision ') + (d.revision ?? '—'),
            btn(
              syncState(d.state) + '  ›',
              () => {
                modelPage = i;
                show('device-sync');
              },
              'link',
            ),
          ),
        );
      });
      append(
        m,
        list,
        div(
          'room',
          hint(
            t('설정 ', 'Revision ') +
              pref.revision +
              '   ·   ' +
              t('반영 후 새 Codex 세션에서 확인하세요.', 'Use a new Codex session after syncing.'),
          ),
        ),
      );
    }
    append(
      m,
      div(
        'two',
        back(local, t('내 기기로', 'My device')),
        inline(act(t('공유 모델 연결', 'Shared model'), 550, 'flat'), dashboard()),
      ),
    );
  }
  function contextDetails(m) {
    const used = Math.floor((m.context * m.effectivePercent) / 100);
    const auto = Math.min(m.autoCompact, Math.floor((m.context * 9) / 10));
    return section(
      t('Codex 컨텍스트와 자동 압축 기준', 'Codex context and auto-compaction'),
      div(
        'compact',
        row(t('카탈로그 컨텍스트', 'Catalog context'), m.slug, count(m.context)),
        row(t('유효 컨텍스트', 'Usable context'), m.effectivePercent + '%', count(used)),
        row(
          t('자동 압축 기준', 'Auto-compaction threshold'),
          t('CLI가 이전 대화 요약을 요청하는 기준', 'When Codex requests a history summary'),
          count(auto),
        ),
        hint(
          t(
            'Codex CLI 0.177.4의 카탈로그 기준입니다. 기기별 설정과 실행 중인 세션은 다를 수 있습니다. Pod의 Caveman 요청 압축은 별개입니다.',
            'Catalog defaults for Codex CLI 0.177.4. Local overrides and running sessions can differ. Caveman request compression is separate.',
          ),
        ),
      ),
    );
  }
  function syncState(key) {
    return (
      {
        applied: t('파일 반영 확인', 'Synced'),
        waiting: t('연결 대기', 'Waiting'),
        pending: t('동기화 필요', 'Pending'),
        conflict: t('직접 수정 · 충돌', 'Conflict'),
        unavailable: t('모델 확인 필요', 'Unavailable'),
        unverified: t('목록 확인 필요', 'Unverified'),
      }[key] || t('응답 대기', 'No recent report')
    );
  }
  function syncDetail(m) {
    const g = s.group,
      d = g.devices[modelPage];
    if (!d) {
      show('');
      return;
    }
    append(
      m,
      head(
        sys(),
        (d.current ? t('이 PC', 'This PC') : d.device) + ' ' + t('동기화', 'sync'),
        back(() => show('')),
      ),
      status(syncState(d.state), d.state === 'applied'),
      row(
        t('목표 설정', 'Desired setting'),
        modelLabel(
          g.preference.model,
          g.models.find((x) => x.slug === g.preference.model),
        ),
        String(g.preference.revision),
      ),
      row(
        t('기기 기록', 'Device report'),
        t('마지막으로 확인한 설정 번호', 'Last acknowledged revision'),
        String(d.revision ?? '—'),
      ),
      box(
        t('설정 파일 기준', 'Based on file state'),
        d.state === 'conflict'
          ? t(
              '기기에서 직접 바꾼 값은 유지합니다. 해당 기기에서 충돌을 해결한 뒤 다시 확인하세요.',
              'Resolve the local settings conflict on the device first.',
            )
          : d.state === 'unverified'
            ? t(
                '이 기기가 설정 번호는 보냈지만 모델 목록의 일치 여부는 확인되지 않았습니다. 이전 브리지에서는 실제로 반영되어도 이 상태가 표시될 수 있습니다.',
                'The device reported a revision without a verifiable catalog. Older bridges may show this even after applying the change.',
              )
            : t(
                '실행 중인 Codex 세션을 강제로 재시작하지 않습니다.',
                'Open Codex sessions are not restarted automatically.',
              ),
      ),
      buttons(
        act(t('다시 확인', 'Reload'), 560),
        d.current
          ? act(t('이 PC 동기화', 'Sync this PC'), 459, 'main')
          : btn(t('내 기기 목록', 'My devices'), local, 'main'),
      ),
    );
  }
  function modelChoice(m) {
    const g = s.group,
      opts = [
        ['0', t('원래 모델 설정으로 복원', 'Restore original model')],
        ...g.models.map((x, i) => [String(i + 1), x.slug]),
      ];
    const selected = g.preference.model ? g.models.findIndex((v) => v.slug === g.preference.model) + 1 : 0;
    append(
      m,
      head(
        sys(),
        t('내 기본 모델 선택', 'Choose my model'),
        back(() => show(''), t('취소', 'Cancel')),
      ),
      select(t('사용 가능한 모델', 'Available models'), 561, opts, selected),
    );
    const note = div('notice');
    const el = m.querySelector('select');
    function update() {
      const item = g.models[Number(el.value) - 1];
      note.textContent = item
        ? modelLabel(item.slug, item)
        : t('이 기기 그룹의 모델 지정을 해제합니다.', 'Remove the preference for this group.');
    }
    el.addEventListener('change', update);
    update();
    append(
      m,
      note,
      box(
        t('내 기기에만 적용', 'Only on my devices'),
        t(
          '다른 사용자의 기본 모델과 서버 정책은 유지합니다.',
          'Other users and server policy are unchanged.',
        ),
      ),
      buttons(
        act(
          t('내 기본 모델 저장', 'Save model'),
          564,
          'main',
          () => ({ 561: value(561), 563: g.preference.automatic }),
          '',
          false,
        ),
      ),
    );
  }

  function sshPage(m) {
    append(
      m,
      steps(1, t('SSH로 서버 찾기', 'Find a server via SSH')),
      suggest(
        t('SSH 별칭 또는 접속 주소', 'SSH alias or destination'),
        201,
        'user@host',
        field(201),
        s.aliases,
      ),
      hint(
        t(
          'Windows에 저장된 SSH 키를 먼저 사용합니다. 필요한 경우에만 암호를 묻습니다.',
          'Use the SSH keys on this PC first. Ask for a password only when necessary.',
        ),
      ),
    );
    const resume = act(t('이전 검사 결과', 'Previous result'), 228, 'flat');
    const f = m.querySelector('input');
    const next = act(t('접속 확인', 'Check connection'), 245, 'main', () => ({ 201: value(201) }));
    function validate() {
      next.disabled = !f.value.trim();
      resume.disabled = disabled(228) || f.value !== field(201);
    }
    validate();
    f.addEventListener('input', validate);
    f.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.isComposing) next.click();
    });
    append(
      m,
      buttons(
        back(() => local(), t('이전', 'Back')),
        disabled(228) ? null : resume,
        next,
      ),
    );
  }
  function prepare(m) {
    if (s.firstSetup) {
      append(
        m,
        head(field(201), t('내 서버 준비', 'Set up my server')),
        row(t('SSH 연결', 'SSH connection'), field(229), status(t('연결됨', 'Connected'))),
        section(
          t('고급 설정', 'Advanced settings'),
          div('', hint(field(230)), buttons(act(t('설치 도구만 준비', 'Prepare tools only'), 231))),
        ),
        buttons(
          act(t('이전', 'Back'), 232, 'flat'),
          act(
            t('설치하고 이 PC 연결', 'Install and connect this PC'),
            587,
            'main',
            () => ({}),
            '',
            disabled(231),
          ),
        ),
      );
      return;
    }
    append(
      m,
      steps(2, t('설치 환경 확인', 'Check requirements')),
      row(t('SSH 연결', 'SSH connection'), field(229), status(t('연결됨', 'Connected'))),
      box(t('Linux 도구', 'Linux tools'), field(230), disabled(231) ? 'attention' : ''),
      hint(
        t(
          '이 단계는 Linux 도구만 준비합니다. Pod 생성 전에는 한 번 더 확인합니다.',
          'Only the Linux tools are prepared here. Pod creation is confirmed separately.',
        ),
      ),
      buttons(
        act(t('접속 대상 변경', 'Change server'), 232, 'flat'),
        act(t('다시 검사', 'Check again'), 233),
        act(field(231) || t('도구 준비', 'Prepare tools'), 231, 'main'),
      ),
    );
  }
  function servers(m) {
    const d = pod();
    append(
      m,
      steps(3, t('내 서버 선택', 'Choose my server')),
      div(
        'svline',
        pair(t('내 Pod', 'My Pods') + ' · ' + s.pods.length, field(229)),
        act(t('목록 갱신', 'Refresh list'), 234, 'flat'),
      ),
    );
    const list = div('room');
    s.pods.forEach((p, i) => {
      const b = btn(
        '',
        () => send(7001, { 202: p.name }),
        'device' + (s.selected === i ? ' selected' : ''),
      );
      b.replaceChildren(n('span', 'badge', 'Pod'), pair(p.name, p.endpoint), status(p.status, p.active));
      list.append(b);
    });
    append(m, list);
    if (d) {
      append(
        m,
        buttons(
          act(t('연결 파일 발급', 'Issue file'), 235, 'flat'),
          act(t('구성 및 로그인', 'Pod & login'), 530),
          d.active
            ? act(t('이 PC 연결', 'Connect this PC'), 584, 'main', () => ({}), '', disabled(472))
            : act(t('시작', 'Start'), 213, 'main'),
        ),
        section(
          t('서버 유지보수', 'Maintenance'),
          div(
            '',
            row(
              d.name,
              t(
                '이 Pod를 사용하는 모든 기기에 영향을 줄 수 있습니다.',
                'Changes may affect all its devices.',
              ),
              act(t('상태 확인', 'Status'), 211, 'link'),
            ),
            inline(
              act(t('연결 검사', 'Check connection'), 472),
              act(t('시작', 'Start'), 213),
              act(t('중지…', 'Stop…'), 214),
              act(t('다시 시작…', 'Restart…'), 215),
              act(t('장치 및 로그인', 'Access & sign-in'), 236),
              act(t('Pod 삭제…', 'Delete Pod…'), 464, 'danger'),
            ),
          ),
        ),
      );
    } else if (!s.pods.length)
      append(
        m,
        box(
          t('등록된 Pod가 없습니다', 'No registered Pods'),
          t('이 계정에서 새 Pod를 설치할 수 있습니다.', 'Install a Pod with this account.'),
        ),
      );
    append(
      m,
      div(
        'two',
        act(t('접속 대상 변경', 'Change host'), 239, 'flat'),
        inline(act(t('이 PC로', 'This PC'), 7, 'flat'), act(t('＋ 새 Pod 설치', '＋ Install a Pod'), 238)),
      ),
    );
  }
  function createPod(m) {
    const ip = field(203);
    const names = new Set(s.pods.map((p) => p.name));
    let suggested = 'opencodex';
    for (let n = 2; names.has(suggested); n++) suggested = 'opencodex' + n;
    const web = check(t('OpenCodex 웹 화면 사용', 'Enable OpenCodex dashboard'), 2250, true);
    const webPort = input(
      t('웹 포트', 'Web port'),
      225,
      t('자동 선택', 'Automatic'),
      field(225) === '자동' || field(225) === 'auto' ? '' : field(225),
    );
    web.querySelector('input').addEventListener('change', (e) => {
      webPort.hidden = !e.target.checked;
    });
    const address = input(t('서버 LAN IP', 'LAN address'), 203, '192.168.1.20', ip);
    const fields = () => ({
      240: value(240) || suggested,
      203: value(203),
      514: value(514) || 'auto',
      225: tick(2250) ? value(225) || 'auto' : '',
      517: tick(517),
      241: value(241),
      204: value(204) === 'device',
    });
    append(
      m,
      head(field(201) || username(), t('개인 서버 만들기', 'Create a personal server')),
      input(t('서버 이름', 'Pod name'), 240, suggested, field(240) || suggested),
      !ip ? address : null,
      section(
        t('고급 설정', 'Advanced settings'),
        div(
          '',
          select(
            t('OpenAI 인증 위치', 'OpenAI authentication'),
            204,
            [
              ['server', t('개인 Pod의 계정 풀', 'Account pool in my Pod')],
              ['device', t('기기별 Codex 로그인 전달', 'Forward sign-in from each device')],
            ],
            flag(204) ? 'device' : 'server',
          ),
          ip ? address : null,
          web,
          div(
            'fields room',
            input(
              t('일반 포트', 'Gateway port'),
              514,
              t('자동 선택', 'Automatic'),
              field(514) === 'auto' ? '' : field(514),
            ),
            webPort,
          ),
          check(t('포트가 사용 중이면 다른 번호 선택', 'Choose a free port if busy'), 517, true),
          input(t('서버 이미지', 'Server image'), 241, t('동봉 이미지', 'Bundled image'), field(241)),
          section(t('설치 버전', 'Bundled versions'), bundle()),
          buttons(act(t('서버만 설치…', 'Install server only…'), 212, '', fields)),
        ),
      ),
      buttons(
        act(t('이전', 'Back'), 242, 'flat'),
        act(
          t('설치하고 이 PC 연결', 'Install and connect this PC'),
          583,
          'main',
          fields,
          '',
          disabled(212),
        ),
      ),
    );
  }
  function setupProgress() {
    const nstage = s.setupStage;
    const m = n('main', 'single');
    const titles = [
      t('Codex CLI', 'Codex CLI'),
      t('서버 준비', 'Server setup'),
      t('Pod 확인', 'Pod check'),
      t('연결 검사', 'Connection check'),
      t('모델 동기화', 'Sync models'),
    ];
    append(
      m,
      head(t('자동 설정', 'Automatic setup'), field(11) || titles[nstage - 1]),
      div('steps', ...titles.map((_, i) => n('span', nstage > i ? 'passed' : ''))),
    );
    const list = div('compact');
    titles.forEach((title, i) =>
      list.append(
        row(
          title,
          '',
          i + 1 < nstage
            ? status(t('완료', 'Done'))
            : i + 1 === nstage
              ? status(t('진행 중', 'Running'))
              : hint(t('대기', 'Waiting')),
        ),
      ),
    );
    m.append(list);
    root.replaceChildren(
      div(
        'window',
        n('header', 'top', div('brand inline', n('span', 'monogram'), 'CaveCodex Hub')),
        m,
        footer(),
      ),
    );
  }
  function network(m) {
    const d = pod(),
      active = !disabled(573);
    const out = s.outbound;
    const refreshing = out?.auto === 'on' && out.stale;
    const obstructed =
      out?.online &&
      (out.stale ||
        ['dns', 'https'].includes(out.state) ||
        ['review', 'conflict', 'paused'].includes(out.auto));
    append(
      m,
      s.deployment
        ? head(
            username(),
            t('이미지 교체 후 연결 확인', 'Connection check after update'),
            act(t('Pod 구성', 'Pod settings'), 530),
          )
        : steps(4, (d?.name || '') + t(' 연결 확인', ' connection')),
      s.deployment ? box(t('이미지 작업 결과', 'Image operation'), s.deployment) : null,
      hint(field(473)),
      row(t('Pod 실행', 'Service'), d?.endpoint || '', status(d?.status || '—', d?.active)),
      row(
        t('이 PC에서 서버로', 'This PC to Pod'),
        field(474),
        status(active ? t('정상', 'OK') : t('확인 필요', 'Check'), active),
      ),
      d?.web ? row(t('원본 웹', 'Dashboard'), field(475), String(d.web)) : null,
      row(
        t('서버에서 외부로', 'Pod to Internet'),
        field(501) + (out?.auto === 'on' ? t(' · 자동 갱신 켜짐', ' · Auto-refresh on') : ''),
        act(
          obstructed && out.canApply && !refreshing && out.auto !== 'conflict'
            ? t('허용 범위 검토', 'Review access')
            : t('외부 통신 확인', 'Review egress'),
          502,
          obstructed && !refreshing ? 'main' : 'link',
        ),
      ),
      box(
        obstructed
          ? refreshing
            ? t('자동 갱신 대기 중', 'Waiting for automatic refresh')
            : ['paused', 'review', 'conflict'].includes(out.auto)
              ? t('자동 갱신 확인 필요', 'Check automatic refresh')
              : out.stale
                ? t('기존 규칙 갱신 필요', 'Refresh saved rules')
                : out.state === 'dns'
                  ? t('Pod의 DNS 조회 실패', 'Pod DNS lookup failed')
                  : t('Pod의 HTTPS 연결 실패', 'Pod HTTPS failed')
          : t('연결 상태', 'Connection status'),
        field(476),
        active && !obstructed ? '' : 'attention',
      ),
    );
    if (!disabled(477) || !disabled(478) || !disabled(480)) {
      const options = div(
        '',
        check(t('일반 연결 허용', 'Allow gateway'), 477, flag(477), disabled(477)),
        d?.web ? check(t('웹 화면 허용', 'Allow web'), 478, flag(478), disabled(478)) : null,
      );
      const allow = act(
        t('선택한 포트 허용…', 'Allow ports…'),
        479,
        '',
        () => ({ 477: tick(477), 478: tick(478) }),
        '',
        false,
      );
      function update() {
        allow.disabled = ![...options.querySelectorAll('input')].some((x) => !x.disabled && x.checked);
      }
      update();
      options.addEventListener('change', update);
      options.append(inline(disabled(480) ? null : act(t('허용 취소…', 'Revoke…'), 480, 'danger'), allow));
      append(m, section(t('이 PC의 방화벽 허용 범위', 'Firewall access'), options, !active));
    }
    if (s.deployment) {
      append(
        m,
        hint(
          t(
            '모델 응답은 별도 검사입니다. 직접 실행할 때만 사용량이 발생할 수 있습니다.',
            'Model responses are tested separately. A live test may incur usage.',
          ),
        ),
        div(
          'two',
          act(t('Pod 목록', 'My Pods'), 481, 'flat'),
          inline(
            act(t('다시 검사', 'Check again'), 482),
            act(t('실제 Codex 요청…', 'Test Codex…'), 503, obstructed ? '' : 'main'),
          ),
        ),
      );
      return;
    }
    append(
      m,
      div(
        'two',
        act(t('Pod 목록', 'My Pods'), 481, 'flat'),
        inline(
          act(t('다시 검사', 'Check again'), 482),
          act(t('이 PC 바로 연결…', 'Connect this PC…'), 573, obstructed ? '' : 'main'),
        ),
      ),
      div(
        'two',
        act(t('Pod 구성 및 로그인', 'Pod & sign-in'), 530, 'link'),
        inline(
          act(t('파일 발급', 'Issue file'), 483, 'flat'),
          act(t('실제 Codex 요청…', 'Test Codex…'), 503, 'flat'),
        ),
      ),
    );
  }
  function outbound(m) {
    m.classList.add('egress');
    const out = s.outbound;
    const pending = out?.canApply && !disabled(509);
    const offer = out?.canEnableAuto && !disabled(581);
    const stop = out?.canDisableAuto && !disabled(582);
    const managed = out?.auto === 'on';
    const warning = out?.auto === 'review' || out?.auto === 'conflict' || out?.auto === 'paused';
    const autoLabel =
      out?.auto === 'paused'
        ? t('자동 갱신 중단됨', 'Refresh paused')
        : out?.auto === 'conflict'
          ? t('자동 갱신 설정 확인 필요', 'Timer conflict')
          : out?.auto === 'review'
            ? t('허용 범위 확인 필요', 'Review required')
            : managed
              ? t('자동 갱신 켜짐', 'Auto-refresh on')
              : t('한 번 승인하고 자동 갱신', 'Approve once and keep rules updated');
    const autoNote =
      out?.auto === 'conflict'
        ? t(
            '등록 정보나 서비스 파일이 변경됐습니다. 서버에서 확인하기 전까지 규칙을 자동으로 바꾸지 않습니다.',
            'Registration or unit files changed. Review them on the server before resuming.',
          )
        : out?.auto === 'paused'
          ? t(
              'Linux의 자동 갱신이 중단됐습니다. 현재 규칙을 검토한 뒤 다시 켜세요.',
              'The Linux timer is inactive. Review the current rules before resuming.',
            )
          : out?.auto === 'review'
            ? t(
                '현재 설정이 승인 범위와 다르거나 확인되지 않았습니다. 새 DNS 서버는 직접 검토해야 합니다.',
                'The current settings differ from the approved scope or could not be verified. New resolvers require review.',
              )
            : t(
                '창을 닫아도 Linux가 5분마다 이 Pod와 대상 도메인의 IP 변경을 확인해 UFW 규칙을 갱신합니다. PC 접속 권한은 유지합니다.',
                'Linux checks this Pod’s IP, MAC and the listed hosts every five minutes, even with this window closed. PC access stays unchanged.',
              );
    const state = out?.stale
      ? managed
        ? t('자동 갱신 대기 중', 'Waiting for refresh')
        : t('주소 변경 · 규칙 갱신 필요', 'Addresses changed · review access')
      : out?.state === 'dns'
        ? t('DNS 조회 실패', 'DNS lookup failed')
        : out?.state === 'https'
          ? t('HTTPS 연결 실패', 'HTTPS failed')
          : out?.state === 'tls'
            ? t('HTTPS 연결 확인', 'HTTPS verified')
            : t('검사 필요', 'Check required');
    append(
      m,
      head(
        username(),
        t('Pod 외부 통신', 'Pod outbound access'),
        act(t('연결 확인으로', 'Back to checks'), 511),
      ),
      out?.online
        ? row(t('이 PC → Pod', 'This PC → Pod'), pod()?.name || '', status(t('정상', 'Connected')))
        : null,
      out
        ? row(
            t('Pod → OpenAI', 'Pod → OpenAI'),
            out.domains,
            status(state, out.state === 'tls' && !out.stale),
          )
        : null,
      offer || managed || warning
        ? box(autoLabel, autoNote, warning ? 'attention' : '')
        : pending
          ? box(
              t('이 Pod를 쓰는 모든 기기에 적용됩니다', 'Applies to every device on this Pod'),
              t(
                '승인한 규칙은 Linux UFW에 저장합니다. PC를 바꿔도 유지됩니다. Pod나 목적지 주소가 달라지면 다시 확인하세요.',
                'Approved rules are stored in Linux UFW for this Pod. Recheck if Pod or destination addresses change.',
              ),
              'attention',
            )
          : box(field(505), field(508), out?.state === 'tls' ? '' : 'attention'),
      warning && !offer && field(508) ? hint(field(508)) : null,
      hint(field(504)),
      row('DNS · UDP/TCP 53', '', field(506).split(/\r?\n/).at(-1)),
      row('HTTPS · TCP 443', '', field(507).split(/\r?\n/).at(-1)),
      buttons(
        act(t('다시 검사', 'Recheck'), 512),
        pending && offer ? act(t('현재 주소만 허용…', 'Fixed addresses only…'), 509, 'flat') : null,
        pending && !offer
          ? act(
              out.stale
                ? t('규칙 갱신 후 재검사…', 'Refresh and recheck…')
                : t('허용 후 재검사…', 'Allow and recheck…'),
              509,
              'main',
            )
          : null,
        offer
          ? act(
              managed
                ? t('지금 갱신…', 'Refresh now…')
                : out.auto === 'review'
                  ? t('다시 승인하고 갱신…', 'Review and refresh…')
                  : out.auto === 'paused'
                    ? t('자동 갱신 다시 켜기…', 'Resume auto-refresh…')
                    : out.canApply
                      ? t('허용 및 자동 갱신…', 'Allow and auto-refresh…')
                      : t('자동 갱신 켜기…', 'Enable auto-refresh…'),
              581,
              'main',
            )
          : null,
      ),
      pending || (offer && out?.state !== 'tls')
        ? act(t('지금은 건너뛰기 · 로컬 모델만 사용', 'Skip for now · local models only'), 511, 'link')
        : null,
      disabled(510) && !stop
        ? null
        : section(
            t('저장한 외부 규칙 관리', 'Manage saved outbound rules'),
            div(
              '',
              stop
                ? hint(
                    t(
                      '자동 갱신만 끄면 현재 규칙은 남습니다. 허용을 취소하면 이 Pod의 자동 갱신과 외부 규칙이 함께 제거됩니다.',
                      'Stopping refresh keeps the current rules. Revoking access also removes this Pod’s outbound rules.',
                    ),
                  )
                : null,
              buttons(
                stop ? act(t('자동 갱신 끄기…', 'Stop auto-refresh…'), 582) : null,
                disabled(510) ? null : act(t('외부 허용 취소…', 'Revoke access…'), 510, 'danger'),
              ),
            ),
          ),
    );
  }
  function bundle(c = { opencodex: '2.100.22', caveman: '5.1.0', codex: '0.177.3' }) {
    return div(
      'compact',
      row('OpenCodex', t('모델과 계정 연결', 'Routing and accounts'), c.opencodex || '—'),
      row('Caveman', t('요청 압축 · 프록시', 'Compression and proxy'), c.caveman || '—'),
      row('Codex CLI', t('Pod 내부 로그인과 검사', 'Sign-in and testing inside the Pod'), c.codex || '—'),
    );
  }
  function podHome(m) {
    const d = pod(),
      c = s.components || {};
    const signed = c.mode === 'pool' && c.roster === true && c.eligible > 0;
    if (s.upgrade) {
      append(
        m,
        head(t('내 서버 · ', 'My server · ') + username(), t('Pod 구성 및 업데이트', 'Pod & updates')),
        box(
          t(
            'Pod 설정을 관리하려면 Linux 도구를 갱신하세요',
            'Update the Linux tool to manage Pod settings',
          ),
          t(
            '이 SSH 계정의 cavectl만 갱신합니다. 이미지를 교체하거나 기존 기기와 로그인을 변경하지 않습니다.',
            'Update only cavectl for this SSH account. Running Pods, devices and logins stay in place.',
          ),
          'attention',
        ),
        div(
          'two',
          act(t('Pod 목록', 'My Pods'), 541, 'flat'),
          act(t('도구 갱신…', 'Update tool…'), 540, 'main'),
        ),
      );
      return;
    }
    append(
      m,
      head(
        t('내 서버 · ', 'My server · ') + username(),
        t('Pod 구성 및 업데이트', 'Pod & updates'),
        btn(t('업데이트 확인', 'Check updates'), () => show('versions'), signed ? 'main' : '', !d?.active),
      ),
      div(
        'panel',
        div(
          'svline',
          pair(
            'OpenAI · openai',
            d?.forward ? t('기기별 로그인 사용 중', 'Per-device login') : poolLabel(c),
          ),
          d?.forward
            ? hint(t('기기 인증 전달', 'Credential forwarding'))
            : c.openai === undefined && d?.active
              ? act(t('구성 확인', 'Check status'), 533, 'main')
              : btn(
                  t('Codex OAuth 로그인', 'Codex OAuth login'),
                  () => show('login'),
                  signed ? '' : 'main',
                  disabled(534),
                ),
        ),
        d?.forward
          ? hint(
              t(
                '이 연결은 기기의 인증을 전달합니다. 풀을 사용하려면 서버 인증으로 준비한 개인 Pod를 선택하세요.',
                'This Pod forwards device credentials. Choose a server-auth Pod to use the pool.',
              ),
            )
          : row(
              t('계정 상태', 'Account status'),
              c.roster === true
                ? t('추가 계정 ', 'Additional accounts ') +
                    count(c.poolTotal) +
                    t('개', '') +
                    '  ·  ' +
                    (c.login === 'signed'
                      ? t('기본 계정 로그인됨', 'Main signed in')
                      : c.login === 'missing'
                        ? t('기본 계정 미로그인', 'Main signed out')
                        : t('기본 계정 미확인', 'Main status unknown'))
                : t('구성 확인으로 계정 목록을 확인하세요.', 'Check status to load the account list.'),
              signed
                ? btn(t('Pod 요청 검사', 'Test Pod'), () => show('pod-check'), 'link', disabled(539))
                : null,
            ),
      ),
      div('svline', main(t('함께 설치한 구성요소', 'Installed components')), tag(d?.status || '')),
      bundle(c),
      div(
        'room',
        hint(
          t(
            '세 구성요소는 호환되는 이미지로 함께 업데이트합니다. 각 기기의 CLI는 그대로 유지됩니다.',
            'Update these components as one compatible image. Device CLIs stay separate.',
          ),
        ),
      ),
    );
    if (!d?.active)
      append(
        m,
        box(
          t('중지된 Pod', 'Stopped Pod'),
          t('목록에서 이 Pod를 먼저 시작하세요.', 'Start it from My Pods.'),
          'attention',
        ),
      );
    else if (c.openai === false)
      append(
        m,
        box(
          t('공급자 확인 필요', 'Provider mismatch'),
          t('Pod의 내장 openai 설정과 경로를 확인하세요.', 'Review the openai provider and Pod route.'),
          'attention',
        ),
      );
    append(
      m,
      div(
        'two',
        act(t('Pod 목록', 'My Pods'), 541, 'flat'),
        inline(
          c.openai === undefined && d?.active && !d?.forward
            ? null
            : act(t('구성 확인', 'Check status'), 533, 'flat'),
          !signed
            ? btn(t('Pod 요청 검사', 'Test Pod'), () => show('pod-check'), 'link', disabled(539))
            : null,
          act(t('공유 로컬 모델 연결', 'Shared model'), 537, 'link'),
        ),
      ),
    );
    if (c.shared === 'configured')
      append(m, hint(t('공유 모델 서비스가 등록돼 있습니다.', 'A shared model service is registered.')));
    append(
      m,
      section(
        t('더 보기', 'More'),
        inline(
          act(t('장치 및 로그인', 'Devices & sign-in'), 236),
          act(t('구성 업데이트 및 복구', 'Update or recover'), 536),
        ),
      ),
    );
  }
  function versions(m) {
    const current = s.components || {};
    append(
      m,
      head(
        username(),
        t('업데이트 확인', 'Check updates'),
        back(() => show('')),
      ),
      hint(
        t(
          '설치된 버전과 현재 폴더에 동봉한 이미지의 버전을 비교합니다.',
          'Compare installed versions with the image bundled in this folder.',
        ),
      ),
      row('OpenCodex', current.opencodex || '—', '2.100.22'),
      row('Caveman', current.caveman || '—', '5.1.0'),
      row('Codex CLI', current.codex || '—', '0.177.3'),
      box(
        t('동봉 서버 이미지', 'Bundled image'),
        s.bundle +
          ' · ' +
          t(
            '세 프로그램의 버전이 같아도 게이트웨이는 다를 수 있습니다.',
            'The gateway can differ even when all three match.',
          ),
      ),
      buttons(act(t('업데이트 및 복구 검토', 'Review update and recovery'), 536, 'main')),
    );
  }
  function poolLabel(c) {
    if (c.mode !== 'pool')
      return c.mode === 'direct'
        ? t('직접 연결 모드', 'Direct mode')
        : t('모드 확인 필요', 'Check account mode');
    if (c.roster !== true) return t('풀 모드 · 계정 목록 미확인', 'Pool mode · roster unavailable');
    if (c.eligible === 0)
      return !c.poolTotal && c.login === 'missing'
        ? t('풀 모드 · 로그인 필요', 'Pool mode · sign in')
        : t('풀 모드 · 계정 확인 필요', 'Pool mode · check accounts');
    return t('풀 모드 · 사용 대상 ', 'Pool mode · eligible ') + count(c.eligible) + t('개', '');
  }
  function login(m) {
    const c = s.components || {};
    const active = !!pod()?.active && !s.upgrade && !pod()?.forward;
    const signed = c.login === 'signed';
    const allow = active && c.mode === 'pool' && c.openai === true;
    append(
      m,
      head(
        username(),
        t('Codex OAuth 로그인', 'Codex OAuth login'),
        back(() => show('')),
      ),
      row(
        'OpenAI · openai',
        poolLabel(c),
        act(t('구성 확인', 'Check status'), 533, 'link', () => ({}), 'login'),
      ),
      row(
        t('추가 계정', 'Additional accounts'),
        t('원본 OpenCodex 계정 풀에 저장', 'Stored in the OpenCodex pool'),
        c.roster === true
          ? count(c.poolReady) + ' / ' + count(c.poolTotal) + t('개 사용 대상', ' eligible')
          : '—',
      ),
      row(
        t('Pod 기본 계정', 'Pod main account'),
        'Codex CLI',
        signed
          ? status(t('로그인됨', 'Signed in'))
          : hint(c.login === 'missing' ? t('로그인 안 됨', 'Not signed in') : t('상태 미확인', 'Unknown')),
      ),
    );
    if (!allow) {
      if (active && c.openai === true && c.mode === 'direct') {
        append(
          m,
          box(
            t('현재 직접 연결 모드입니다', 'Currently in direct mode'),
            t(
              'OpenAI 계정 풀 사용을 먼저 켜세요. 변경 전에 영향을 확인합니다.',
              'Review the change before switching OpenAI to pool mode.',
            ),
          ),
          buttons(act(t('풀 모드로 전환…', 'Enable pool mode…'), 579, 'main', () => ({}), 'login')),
        );
      } else
        append(
          m,
          box(
            t('로그인 전 확인', 'Before signing in'),
            t(
              '서버 인증을 사용하는 개인 Pod에서 도구와 openai 구성을 확인하세요.',
              'Check the tool and openai configuration on your private server-auth Pod.',
            ),
            'attention',
          ),
        );
      return;
    }
    const owner = check(t('내 기기만 사용하는 개인 Pod입니다.', 'Only my devices use this Pod.'), 900);
    const add = act(
      t('브라우저로 풀에 계정 추가', 'Add pool account in browser'),
      534,
      'main',
      () => ({}),
      'login',
      true,
    );
    const primary = act(
      t('Pod 기본 계정 OAuth 로그인', 'Sign in to Pod Codex'),
      577,
      '',
      () => ({}),
      'login',
      true,
    );
    const device = act(t('기기 코드 로그인', 'Use device code'), 578, '', () => ({}), 'approval', true);
    owner.querySelector('input').addEventListener('change', (e) => {
      add.disabled = !e.target.checked || disabled(534);
      primary.disabled = !e.target.checked || disabled(577) || c.login !== 'missing';
      device.disabled = !e.target.checked || disabled(578) || c.login !== 'missing';
    });
    append(
      m,
      box(
        t('기본 브라우저에서 승인하세요', 'Approve in your browser'),
        t(
          '기기 코드 없이 로그인합니다. 풀에 계정을 추가해도 Pod의 기본 로그인과 기존 계정은 유지됩니다.',
          'No device code. Adding an account preserves existing accounts and the CLI login.',
        ),
      ),
      owner,
      buttons(!signed && c.login === 'missing' ? primary : null, add),
      hint(
        t(
          '승인 결과는 이 PC에서 자동으로 전달됩니다. URL이나 코드를 복사할 필요가 없습니다.',
          'The app handles the callback. No URL or code to paste.',
        ),
      ),
      section(
        t('기타 로그인 방법과 기본 계정 관리', 'Other methods and main account'),
        div(
          '',
          signed
            ? row(
                'Codex CLI',
                t('로그아웃해도 풀에 추가한 계정은 유지됩니다.', 'Additional accounts stay in the pool.'),
                act(t('기본 계정 로그아웃…', 'Sign out main…'), 535, 'danger'),
              )
            : div(
                '',
                hint(
                  t(
                    '기기 코드가 허용된 경우에만 선택하세요. 일반적인 풀 로그인에는 필요하지 않습니다.',
                    'Use device codes only when available. Pool OAuth does not need one.',
                  ),
                ),
                buttons(device),
              ),
          buttons(act(t('기존 브라우저 콜백 방식', 'Manual callback'), 236, 'flat')),
        ),
      ),
      div(
        'two',
        act(t('서버 연결 검사', 'Check connectivity'), 472, 'link'),
        c.eligible > 0
          ? btn(t('Pod 요청 검사', 'Test Pod'), () => show('pod-check'), 'link', disabled(539))
          : null,
      ),
    );
  }
  function browserWait() {
    const phase = s.oauth;
    const heading =
      phase === 1
        ? t('로그인 준비 중', 'Preparing sign-in')
        : phase === 2
          ? t('브라우저 승인 대기', 'Waiting for browser approval')
          : phase === 3
            ? t('계정 등록 확인 중', 'Verifying account')
            : t('취소 중', 'Cancelling');
    const m = n('main', 'single');
    append(
      m,
      head(s.deviceOAuth ? t('기기 로그인', 'Device sign-in') : username(), heading),
      div('steps', ...[1, 2, 3].map((i) => n('span', phase >= i ? 'passed' : ''))),
      box(
        s.deviceOAuth
          ? s.deviceOAuth === 2
            ? labelOf(target) + ' · Codex CLI'
            : t('이 PC · Codex CLI', 'This PC · Codex CLI')
          : pending?.cmd === 577
            ? t('Pod 기본 계정', 'Pod main account')
            : t('OpenCodex 계정 풀', 'OpenCodex account pool'),
        field(11),
      ),
      hint(
        t(
          '브라우저에서 승인을 마치면 이 창이 자동으로 갱신됩니다.',
          'This window updates after you finish signing in through your browser.',
        ),
      ),
    );
    if (phase === 1 || phase === 2) {
      const stop = btn(t('로그인 취소', 'Cancel sign-in'), () => {
        stop.disabled = true;
        window.ipc.postMessage('cancel-oauth');
      });
      m.append(buttons(stop));
    }
    const stamp = div('foot busy', n('span', 'progress'), heading);
    stamp.setAttribute('role', 'status');
    root.replaceChildren(
      div(
        'window',
        n('header', 'top', div('brand inline', n('span', 'monogram'), 'CaveCodex Hub')),
        m,
        stamp,
      ),
    );
  }
  function approval(m) {
    append(
      m,
      head(
        username(),
        t('브라우저 승인', 'Browser approval'),
        back(() => show('')),
      ),
      box(
        t('별도 로그인 창 확인', 'Check the separate sign-in window'),
        t(
          '로그인 창의 안내에 따라 공식 브라우저 화면에서 직접 승인하세요. 창을 닫으면 진행 중인 인증이 중단될 수 있습니다.',
          'Follow the instructions there and approve in your browser. Keep the sign-in window open.',
        ),
      ),
      hint(t('승인 코드는 이 앱에 다시 입력하지 않습니다.', 'Do not paste the device code here.')),
      buttons(act(t('승인 후 계정 확인', 'Check account after approval'), 533, 'main')),
    );
  }
  function podCheck(m) {
    append(
      m,
      head(
        username(),
        t('Pod에서 응답을 확인할까요?', 'Test response from Pod?'),
        back(() => show('')),
      ),
      row(t('요청 위치', 'Request path'), 'Pod Codex CLI → OpenCodex', 'openai'),
      input(t('모델 ID', 'Model ID'), 538, 'caveman-local/model-id', field(538)),
      box(
        t('요청 한 건의 사용량이 발생할 수 있습니다', 'One request may incur charges'),
        t(
          '이 기기의 브리지와 압축은 따로 확인합니다.',
          'This test is separate from device compression and Bridge.',
        ),
        'attention',
      ),
      buttons(act(t('실제 요청 검사…', 'Test response…'), 539, 'main', () => ({ 538: value(538) }))),
    );
  }
  function shared(m) {
    const url = input(
      t('OpenAI 호환 API 주소', 'OpenAI-compatible API base URL'),
      542,
      'https://models.example.org/v1',
      field(542),
    );
    const key = input(
      t('이 사용자의 API 키 · 선택', 'Your API key · optional'),
      543,
      t('필요할 때만 입력', 'Only when needed'),
      '',
      'password',
    );
    url.querySelector('input').addEventListener('input', () => {
      key.querySelector('input').value = '';
    });
    const submit = () => ({
      542: value(542),
      543: secret(543),
      544: value(544),
      545: tick(545),
      546: tick(546),
    });
    append(
      m,
      head(username(), t('공유 로컬 모델 연결', 'Connect shared model'), act(t('돌아가기', 'Back'), 549)),
      hint(
        t(
          '각 개인 Pod에서 같은 모델 주소와 본인에게 발급된 키를 사용합니다.',
          'Use the same address and your own key for each Pod.',
        ),
      ),
      url,
      div(
        'fields',
        key,
        input(
          t('모델 ID · 선택', 'Model ID · optional'),
          544,
          t('비우면 목록 확인', 'Blank to list models'),
          field(544),
        ),
      ),
      check(
        t('Responses API 사용 · 기본값은 Chat Completions', 'Use Responses API · default Chat Completions'),
        546,
        flag(546),
      ),
      check(
        t('신뢰한 사설망의 HTTP 허용 · 암호화되지 않음', 'Allow unencrypted HTTP on a trusted network'),
        545,
        flag(545),
      ),
      box(
        'caveman-local/' + t('모델ID', 'model-id'),
        t(
          '기기 공급자 openai와 기존 OpenAI 로그인은 유지됩니다.',
          'Keep the built-in provider and existing login.',
        ),
      ),
      buttons(
        act(t('목록 확인…', 'Check catalog…'), 547, '', submit),
        act(t('이 Pod에 연결…', 'Connect to this Pod…'), 548, 'main', submit),
      ),
    );
  }

  function maintenance(m) {
    append(
      m,
      head(
        username(),
        t('구성 업데이트 및 복구', 'Update and recovery'),
        act(t('Pod 구성', 'Pod settings'), 530),
      ),
      box(
        t('현재 연결 유지', 'Keep current connections'),
        t(
          '로컬 모델과 계정, 기기 연결을 유지합니다. 교체 후 설정 확인에 실패하면 자동 복구합니다. 재시작 중에는 잠시 연결이 끊깁니다.',
          'Keep local models, accounts and device connections. If settings cannot be verified after the restart, recover the previous state automatically. Expect a short interruption.',
        ),
      ),
      row(t('동봉 서버 이미지', 'Bundled image'), s.bundle),
      input(
        t('사용자 지정 이미지 · 선택', 'Custom image · optional'),
        205,
        t('기본값은 ZIP에 포함된 이미지', 'The default image is bundled in your ZIP'),
        field(205),
      ),
      buttons(
        act(t('이전 이미지로 전환…', 'Previous image…'), 217),
        act(t('백업 후 업데이트…', 'Back up and update…'), 216, 'main', () => ({ 205: value(205) })),
      ),
      section(
        t('고급 · 백업 당시 설정까지 복원', 'Advanced · Restore backed-up settings'),
        div(
          '',
          box(
            t('이미지와 데이터 전체 복원', 'Restore image and data'),
            t(
              '백업 이후에 추가한 모델과 로그인, 기기 설정이 사라질 수 있습니다. 현재 연결을 유지하려면 위의 이전 이미지로 전환을 사용하세요.',
              'Models, logins and settings added since the backup may be lost. To keep your current connections, use Previous image above.',
            ),
            'attention',
          ),
          buttons(act(t('전체 복원…', 'Full restore…'), 580, 'danger')),
        ),
      ),
      section(
        t('Linux 호스트의 CLI', 'Linux host CLI'),
        div(
          '',
          input(t('설치할 버전', 'Version'), 206, 'x.y.z', field(206)),
          inline(
            act(t('버전 확인', 'Check version'), 218),
            act(t('호스트 CLI 업데이트…', 'Update host CLI…'), 219, '', () => ({ 206: value(206) })),
          ),
        ),
      ),
    );
  }
  function issue(m) {
    append(
      m,
      head(username(), t('연결 파일 발급', 'Issue connection file'), act(t('돌아가기', 'Back'), 322)),
      hint(
        t(
          '다른 PC에 가져올 파일입니다. 이 PC는 연결 검사 후 바로 등록할 수 있습니다.',
          'For another PC. Register this PC directly after the connection check.',
        ),
      ),
      div(
        'fields room',
        input(t('새 장치 ID', 'New device ID'), 312, 'workpc', field(312)),
        input(t('같은 사용자의 기존 장치 ID · 선택', 'Existing device ID · optional'), 463, '', field(463)),
      ),
      input(
        t('파일 암호 · 선택', 'File password · optional'),
        314,
        t(
          '비워 두면 파일 소지자가 연결할 수 있습니다.',
          'Without a password, anyone with the file can use it.',
        ),
        '',
        'password',
      ),
      !disabled(316) ? check(t('원본 웹 편집 권한 포함', 'Allow editing in OpenCodex'), 316, false) : null,
      hint(field(447)),
      section(
        t('저장 경로와 로컬 포트', 'File location and local port'),
        div(
          '',
          input(
            t('Linux의 절대 경로', 'Absolute path on Linux'),
            313,
            t('비우면 홈 폴더에 자동 저장', 'Defaults to the Linux home folder'),
            field(313),
          ),
          input(t('첫 로컬 포트 후보', 'Preferred local port'), 321, '18788', field(321) || '18788'),
        ),
      ),
      buttons(
        s.issuer ? act(t('발급 도구 업데이트…', 'Update issuer…'), 247) : null,
        act(t('암호화 파일 발급…', 'Issue encrypted file…'), 315, 'main', () => {
          const data = {
            312: value(312),
            463: value(463),
            314: secret(314),
            316: tick(316),
            321: value(321),
          };
          if (value(313)) data[313] = value(313);
          return data;
        }),
      ),
    );
  }
  function transferred(m) {
    append(
      m,
      head(username(), t('연결 파일 준비 완료', 'Connection file ready')),
      box(t('서버에 저장한 파일', 'Stored on the server'), field(323)),
      hint(
        t(
          '파일과 암호는 서로 다른 방법으로 안전하게 전달하세요.',
          'Share the file and password separately.',
        ),
      ),
      buttons(
        act(t('Pod 목록', 'My Pods'), 20, 'flat'),
        act(t('다른 파일 발급', 'Issue another'), 325),
        act(t('이 PC에 저장…', 'Save on this PC…'), 324, 'main', () => ({}), 'file'),
      ),
    );
  }
  function legacyAccess(m) {
    append(
      m,
      head(username(), t('장치 및 로그인', 'Devices and login'), act(t('뒤로', 'Back'), 243)),
      row(
        t('장치 접근 권한', 'Device access'),
        t('이 Pod에 등록된 기기 목록을 확인합니다.', 'Review registered devices.'),
        act(t('장치 목록', 'List devices'), 220),
      ),
      section(
        t('기기 등록 해제', 'Revoke access'),
        div(
          '',
          input(t('장치 ID', 'Device ID'), 207, ''),
          hint(
            t(
              '이 장치에 연결된 하위 기기의 접근도 중단됩니다.',
              'Devices registered through this one will also lose access.',
            ),
          ),
          buttons(act(t('권한 취소…', 'Revoke…'), 221, 'danger', () => ({ 207: value(207) }))),
        ),
      ),
      section(
        t('기본 계정 · 수동 리디렉션 전달', 'Main login · manual redirect'),
        div(
          '',
          hint(
            t(
              '로그인 창을 열어 두고 브라우저에서 받은 로컬 리디렉션 주소를 입력하세요.',
              'Leave the login window open and enter the local redirect URL from your browser.',
            ),
          ),
          input(t('리디렉션 주소', 'Redirect URL'), 208, '', '', 'password'),
          buttons(
            act(t('로그인 시작…', 'Start sign-in…'), 222),
            act(t('콜백 전달…', 'Submit redirect…'), 223, '', () => ({ 208: secret(208) })),
          ),
        ),
      ),
    );
  }
  function deletePod(m) {
    const p = pod();
    append(
      m,
      head(username(), t('이 Pod를 삭제할까요?', 'Remove this Pod?')),
      box(field(465), field(466), 'attention'),
      hint(field(467)),
      check(
        t('사용처가 없는 전용 이미지도 정리', 'Remove the bundled image only if unused'),
        518,
        false,
        disabled(518),
      ),
      input(field(468) || t('Pod 이름 확인', 'Confirm Pod name'), 469, p?.name || ''),
    );
    const execute = act(
      t('보관 후 Pod 삭제…', 'Archive and remove…'),
      471,
      'danger',
      () => ({ 469: value(469), 518: tick(518) }),
      '',
      true,
    );
    m.querySelector('input[type=text]').addEventListener(
      'input',
      () => (execute.disabled = !p || value(469) !== p.name),
    );
    append(m, buttons(act(t('취소', 'Cancel'), 470), execute));
  }
  function settings(m) {
    append(
      m,
      head(
        'CaveCodex Hub ' + s.version,
        t('제어창 설정', 'Control Room settings'),
        back(() => show('')),
      ),
      row(
        t('표시 언어', 'Language'),
        s.ko ? '한국어' : 'English',
        act(s.ko ? 'English' : '한국어', 6, '', () => ({}), 'settings'),
      ),
      row(
        t('현재 제어창', 'Control Room'),
        s.version,
        act(t('릴리스 보기 ↗', 'Releases ↗'), 119, 'flat', () => ({}), 'settings'),
      ),
      row(t('이 PC', 'This PC'), field(9), act(t('저장된 연결', 'Saved connections'), 18, 'link')),
    );
  }
  function footer() {
    const message = field(11) || field(14);
    let f;
    if (s.busy) f = div('foot busy', n('span', 'progress'), message);
    else if (s.failed) f = div('foot fail', message);
    else if (showReport && message) {
      if (message.includes('\n') || message.length > 110) {
        const lines = message.split(/\r?\n/);
        f = n(
          'details',
          'foot ok',
          n('summary', '', lines[0]),
          div('details', lines.slice(1).join('\n') || message),
        );
        f.open = true;
      } else f = div('foot ok', message);
    } else {
      let about =
        s.page === 16 && !sub
          ? t('연결 파일 또는 SSH로 안전하게 시작하세요.', 'Start with a connection file or SSH.')
          : s.page === 17
            ? field(121)
            : s.page === 12 && sub === 'remote'
              ? t('선택한 기기만 변경합니다.', 'Only change the selected device.')
              : [571, 530].includes(s.page)
                ? t('선택한 서버와 기기의 설정을 확인하세요.', 'Check your selected server and device.')
                : message;
      f = div(
        'foot',
        about ||
          t('필요할 때 왼쪽 위 CaveCodex Hub에서 설정을 확인하세요.', 'Open CaveCodex Hub for settings.'),
      );
    }
    f.setAttribute('role', s.failed ? 'alert' : 'status');
    return f;
  }
  function render() {
    const p = s.profile;
    document.documentElement.lang = s.ko ? 'ko' : 'en';
    const shell =
      !!(p || s.page === 530) &&
      ![
        'settings',
        'server',
        'file',
        'probe',
        'add',
        'wsl',
        'ssh-pc',
        'choice',
        'login',
        'approval',
        'pod-check',
        'versions',
        'device-sync',
      ].includes(sub) &&
      ([17, 19, 530, 27, 571].includes(s.page) || s.page === 12);
    const stage = div('window');
    const brand = btn('', () => show(sub === 'settings' ? '' : 'settings'), 'brand inline');
    brand.setAttribute('aria-label', t('CaveCodex Hub 설정', 'CaveCodex Hub settings'));
    brand.replaceChildren(n('span', 'monogram'), n('span', '', 'CaveCodex Hub'));
    const top = n('header', 'top', brand);
    if (shell)
      top.append(btn(t('서버  ·  ', 'Server  ·  ') + sys() + '  ›', server, 'server', false, 'server'));
    const m = n('main', shell ? 'workspace' : 'single');
    stage.append(top, shell ? div('shell', nav(), m) : m);
    if (sub === 'settings') settings(m);
    else if (sub === 'server') serverPage(m);
    else if (sub === 'tools') tools(m);
    else if (sub === 'probe' && p) requestPage(m);
    else if (sub === 'recover' && s.page === 12) groupRecovery(m);
    else if (sub === 'add') addDevice(m);
    else if (sub === 'wsl' || sub === 'ssh-pc') newDevice(m);
    else if (sub === 'choice' && s.group) modelChoice(m);
    else if (sub === 'device-sync' && s.group) syncDetail(m);
    else if (sub === 'versions') versions(m);
    else if (sub === 'login') login(m);
    else if (sub === 'approval') approval(m);
    else if (sub === 'pod-check') podCheck(m);
    else if (s.page === 16) (sub === 'file' || p ? filePage : welcome)(m);
    else if (s.page === 12 && !target) addDevice(m);
    else {
      const page = {
        8: sshPage,
        12: home,
        17: home,
        18: saved,
        19: appSettings,
        20: servers,
        21: prepare,
        22: createPod,
        23: legacyAccess,
        24: maintenance,
        25: issue,
        26: transferred,
        27: models,
        28: deletePod,
        29: network,
        30: outbound,
        530: podHome,
        531: shared,
        571: models,
      }[s.page];
      if (page) page(m);
      else
        append(
          m,
          head('CaveCodex Hub', field(13)),
          hint(field(14)),
          buttons(act(t('이 PC로', 'This PC'), 7)),
        );
    }
    stage.append(footer());
    if (s.busy) {
      m.inert = true;
      top.inert = true;
      const r = stage.querySelector('nav');
      if (r) r.inert = true;
    }
    root.replaceChildren(stage);
    const key = String(s.page) + ':' + sub + ':' + target;
    if (key !== previous) {
      window.scrollTo(0, 0);
      previous = key;
    }
  }
  function profileKey() {
    return [
      s.profile?.name,
      s.profile?.url,
      s.profile?.model,
      s.profile?.port,
      s.profile?.compression,
      s.profile?.applied,
    ].join('|');
  }
  // A background poll can arrive after pointerdown but before click. Keep
  // the existing DOM alive until the gesture is over. Never use a poll as
  // the acknowledgement of an IPC command still waiting for its response.
  let gesture = false,
    deferredPoll = null;
  function endGesture() {
    gesture = false;
    if (deferredPoll)
      requestAnimationFrame(() => {
        if (!gesture && deferredPoll) {
          const next = deferredPoll;
          deferredPoll = null;
          if (!pending && !busy) window.caveman(next);
        }
      });
  }
  document.addEventListener(
    'pointerdown',
    () => {
      gesture = true;
    },
    true,
  );
  document.addEventListener('pointerup', endGesture, true);
  document.addEventListener('pointercancel', endGesture, true);
  document.addEventListener(
    'keydown',
    (e) => {
      if (e.key === ' ' || e.key === 'Enter') gesture = true;
    },
    true,
  );
  document.addEventListener('keyup', endGesture, true);
  window.addEventListener('blur', endGesture);
  function refresh(current) {
    if (
      !s ||
      pending ||
      s.busy ||
      current.busy ||
      current.failed !== s.failed ||
      s.page !== current.page ||
      current.ko !== s.ko ||
      (current.profile?.name || '') !== displayedProfile
    )
      return false;
    // Never interrupt typing or a selection just because the Bridge polled again.
    if (root.querySelector('input,select,details[open]')) {
      s = current;
      return true;
    }
    return false;
  }
  window.caveman = (state) => {
    if (state.passive) {
      if (pending || busy) return;
      if (gesture && s?.page === state.page && s?.profile?.name === state.profile?.name) {
        deferredPoll = state;
        return;
      }
    }
    deferredPoll = null;
    if (refresh(state)) return;
    const before = s?.page,
      oldKey = s ? profileKey() : '';
    s = state;
    const newProfile = s.profile?.name || '';
    if (newProfile !== displayedProfile) {
      target = '';
      displayedProfile = newProfile;
      lastCheck = '';
    }
    if (oldKey !== profileKey()) lastCheck = '';
    if (s.busy) {
      busy = true;
      if (s.oauth) {
        browserWait();
        return;
      }
      if (s.setupStage) {
        setupProgress();
        return;
      }
      const footerArea = root.querySelector('.foot');
      if (footerArea) {
        footerArea.replaceWith(footer());
        root.querySelectorAll('main,nav,header').forEach((e) => (e.inert = true));
        root.querySelector('.foot')?.setAttribute('role', 'status');
      } else render();
      return;
    }
    const current = pending,
      wasBusy = busy;
    busy = false;
    pending = null;
    if (current) {
      const cmd = current.cmd;
      showReport = wasBusy || s.failed || [534, 547, 548, 108, 109, 458, 7001, 310, 311].includes(cmd);
      if (s.failed && before === s.page) {
        if ([303, 306].includes(cmd) && ['wsl', 'ssh-pc'].includes(sub)) target = '';
      } else {
        sub = current.next || '';
        if (s.page !== before && ![7, 12, 19, 101, 124, 126, 324].includes(cmd)) sub = '';
        if (cmd === 530 && current.next === 'login' && s.page === 530 && !s.upgrade && !pod()?.forward)
          sub = 'login';
        if (
          !wasBusy &&
          before === s.page &&
          [513, 574, 539, 216, 217, 219, 306, 307, 308, 309, 310, 311, 111, 113, 245, 573].includes(cmd)
        )
          sub = current.fromSub;
        if (s.page === 12 && [303, 306].includes(cmd) && s.recovery?.host === target) sub = 'recover';
        if (cmd === 588 && s.page === 12) {
          target = current.target;
          sub = s.recovery?.host === target ? 'recover' : 'remote';
        }
        if (cmd === 513 && wasBusy && !s.failed) lastCheck = profileKey();
        if ([534, 577, 578, 579].includes(cmd) && !wasBusy) sub = 'login';
      }
      if (s.page === 16 && cmd === 324) sub = 'file';
      if (s.page !== 12) target = '';
    } else if (s.page !== before) {
      showReport = false;
      sub = '';
    }
    render();
  };
  window.ipc.postMessage('ready');
})();
