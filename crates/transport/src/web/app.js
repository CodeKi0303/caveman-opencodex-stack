(() => {
  "use strict";
  const el = id => document.getElementById(id);
  const labels = {
    applied: "적용 완료", pending: "반영 중", waiting: "연결 대기", conflict: "설정 충돌",
    unavailable: "모델 확인 필요", offline: "오프라인"
  };
  const help = {
    conflict: "이 PC에서 설정이 직접 변경됐습니다. 로컬 변경을 확인한 뒤 다시 연결하세요.",
    waiting: "이 PC에서 Control Room의 Codex 연결을 적용하세요. Linux는 caveman-client apply --codex-only를 사용하세요.",
    offline: "브리지를 켠 뒤 연결 상태를 확인하세요.",
    unavailable: "모델 목록을 새로고침하고 사용 가능한 모델을 다시 선택하세요."
  };
  const errors = {
    401: "승인이 만료되었거나 기기 접근이 취소되었습니다. 다시 연결하세요.",
    404: "개인 모델 기능이 없는 서버입니다. Pod 업데이트를 확인하세요.",
    409: "다른 기기에서 설정을 변경했습니다. 최신 내용을 확인한 뒤 다시 선택하세요.",
    422: "지금 사용할 수 없는 모델입니다. 목록을 새로고침하세요.",
    429: "연결 요청이 많습니다. 2분 후 다시 시도하세요."
  };
  let session = "", until = 0, loaded = false, busy = false, working = false;
  let pref = null, models = [], choice = null, timeout = 0, generation = 0;
  function notice(text, error = false) {
    clearTimeout(timeout);
    el("notice").textContent = text;
    el("notice").className = error ? "error" : "";
    el("notice").hidden = !text;
    if (text) timeout = setTimeout(() => el("notice").hidden = true, error ? 9000 : 4200);
  }
  function reset() {
    generation++;
    session = "";
    until = 0;
    loaded = busy = working = false;
    pref = choice = null;
    models = [];
    for (const id of ["code", "timer", "choices", "devices", "active", "progress"]) el(id).replaceChildren();
    el("filter").value = "";
    el("account").hidden = el("challenge").hidden = el("logout").hidden = true;
    el("pair").hidden = el("start").hidden = el("start").disabled = false;
  }
  function report(e) {
    if (e.name === "AbortError") return;
    if (e.status === 401) reset();
    notice(errors[e.status] || "서버에 연결할 수 없습니다. Pod와 브리지를 확인한 뒤 다시 시도하세요.", true);
  }
  async function call(path, body) {
    const headers = {"x-caveman-portal": "1"};
    const version = generation;
    if (session) headers["x-caveman-session"] = session;
    const options = {headers, method: body ? "POST" : "GET", credentials: "omit", cache: "no-store", redirect: "error", signal: AbortSignal.timeout(25000)};
    if (body) {
      headers["content-type"] = "application/json";
      options.body = JSON.stringify(body);
    }
    const response = await fetch("/opencodex/" + path, options);
    if (generation !== version) throw new DOMException("", "AbortError");
    if (!response.ok) throw {status: response.status};
    const result = await response.json();
    if (generation !== version) throw new DOMException("", "AbortError");
    return result;
  }
  function node(tag, text, cls) {
    const v = document.createElement(tag);
    v.textContent = text;
    if (cls) v.className = cls;
    return v;
  }
  function buttons() {
    el("save").disabled = busy || !pref || !choice || choice === pref.model || !models.some(m => m.slug === choice);
    el("reset").disabled = busy || !pref || pref.model === null;
    el("refresh").disabled = busy;
  }
  function renderModels() {
    const q = el("filter").value.trim().toLowerCase();
    const list = models.filter(m => (m.name + " " + m.slug).toLowerCase().includes(q));
    const box = el("choices");
    box.replaceChildren(node("legend","사용할 모델","sr"));
    el("count").textContent = list.length + "개";
    for (const m of list) {
      const option = node("label", "", "option");
      const radio = document.createElement("input");
      radio.type = "radio";
      radio.name = "model";
      radio.value = m.slug;
      radio.checked = m.slug === choice;
      radio.addEventListener("change", () => {choice = m.slug; buttons();});
      const text = node("span", "");
      text.append(node("b",m.name));
      if (m.slug !== m.name) text.append(node("small",m.slug));
      option.append(radio, text);
      box.append(option);
    }
    if (!list.length) box.append(node("p",q ? "검색 결과가 없습니다." : "목록 새로고침을 눌러 모델을 불러오세요."));
    buttons();
  }
  function show(data) {
    const box = el("devices");
    box.replaceChildren();
    let applied = 0;
    const hints = new Set();
    for (const d of data.devices) {
      const row = node("li", "");
      const text = node("div", "");
      text.append(node("b",d.device));
      const platform = ({windows: "Windows", linux: "Linux"})[d.platform] || "";
      text.append(node("small",[platform,d.current ? "승인 기기" : ""].filter(Boolean).join(" · ")));
      row.append(text,node("span",labels[d.state] || "확인 중","badge " + d.state));
      box.append(row);
      if (d.state === "applied") applied++;
      if (help[d.state]) hints.add(help[d.state]);
    }
    for (const hint of hints) box.append(node("p", hint, "note"));
    el("devicesCount").textContent = data.devices.length + "대";
    el("progress").textContent = data.devices.length + "대 중 " + applied + "대 적용 완료";
    if (!pref || pref.revision !== data.preference.revision) {
      const edited = pref && pref.model !== choice;
      pref = data.preference;
      choice = pref.model;
      el("active").textContent = choice || "각 PC의 기존 모델";
      if (edited) notice(errors[409],true);
      renderModels();
    }
  }
  async function catalog() {
    models = (await call("models")).models;
    renderModels();
  }
  async function poll() {
    if (!session || working || busy) return;
    working = true;
    try {
      const data = await call("me");
      if (data.pending || busy) return;
      const first = !loaded;
      loaded = true;
      el("pair").hidden = true;
      el("account").hidden = el("logout").hidden = false;
      el("code").replaceChildren();
      if (!pref || data.preference.revision >= pref.revision) show(data);
      if (first) await catalog();
    } catch(e) {report(e);}
    finally {working = false;}
  }
  function tick() {
    if (!session || loaded) return;
    const left = Math.ceil((until - Date.now()) / 1000);
    if (left < 1) {reset(); notice("코드가 만료되었습니다. 새 코드를 받아주세요.",true); return;}
    el("timer").textContent = "승인 대기 중 · " + left + "초";
  }
  el("start").onclick = async () => {
    el("start").disabled = true;
    try {
      const data = await call("start",{});
      session = data.session;
      until = Date.now() + data.seconds * 1000;
      el("code").textContent = data.code.slice(0,5) + "-" + data.code.slice(5);
      el("start").hidden = true;
      el("challenge").hidden = false;
      tick();
    } catch (e) {el("start").disabled = false;report(e);}
  };
  async function save(model) {
    if (!pref || busy) return;
    if (model === null && !confirm("내 기기마다 연결 전에 쓰던 기본 모델로 되돌릴까요?")) return;
    busy = true;
    buttons();
    try {
      const data = await call("save",{model,revision:pref.revision});
      choice = pref.model;
      show({preference:data,devices:[]});
      notice("저장했습니다. 각 PC의 적용 상태를 확인하세요.");
    } catch(e) {report(e);}
    finally {busy=false;buttons();poll();}
  }
  el("filter").oninput = renderModels;
  el("save").onclick = () => save(choice);
  el("reset").onclick = () => save(null);
  el("refresh").onclick = async () => {
    busy = true;
    buttons();
    try {await catalog();notice("모델 목록을 갱신했습니다.");}
    catch (e) {report(e);}
    finally {busy=false;buttons();poll();}
  };
  el("logout").onclick = () => {
    call("logout",{}).catch(() => {});
    reset();
    notice("이 브라우저의 연결을 종료했습니다.");
  };
  window.addEventListener("pagehide",reset);
  setInterval(tick,1000);
  setInterval(() => { if (!loaded || !document.hidden) poll(); },2000);
})();
