//! Model policy is edited in OpenCodex. This panel owns the personal model
//! selection and shows what each device has acknowledged, not session state.
use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) const LOAD_MODELS: i32 = 560;
pub(super) const CHOOSE_MODEL: i32 = 561;
pub(super) const MODEL_DETAILS: i32 = 562;
pub(super) const MODEL_AUTO: i32 = 563;
pub(super) const MODEL_SAVE: i32 = 564;
pub(super) const MODEL_PUSH: i32 = 565;
pub(super) const MODEL_STATES: i32 = 566;

pub(super) struct Snapshot {
    key: [u8; 32],
    pub group: Value,
}
static GROUP: Mutex<Option<Snapshot>> = Mutex::new(None);
pub(super) fn display_group() -> Option<Value> {
    let live = desktop::current();
    let profile = live.account.as_ref()?;
    GROUP
        .lock()
        .ok()?
        .as_ref()
        .filter(|g| g.key == profile.key_id)
        .map(|g| g.group.clone())
}
#[cfg(test)]
pub(super) fn fixture_group(group: Value) -> Snapshot {
    Snapshot {
        key: [0; 32],
        group,
    }
}
pub(super) fn identify(p: &client::Profile) -> [u8; 32] {
    let mut h = Sha256::new();
    for field in [&p.name, &p.url, &p.key] {
        h.update(field.as_bytes());
        h.update([0]);
    }
    h.finalize().into()
}
pub(super) fn state(s: &str) -> &'static str {
    match s {
        "applied" => t("파일 반영 확인", "files synced"),
        "waiting" => t("적용 대기", "waiting"),
        "pending" => t("동기화 대기", "pending"),
        "conflict" => t("직접 수정 · 확인 필요", "local conflict"),
        "unavailable" => t("모델 목록 확인 필요", "model unavailable"),
        "unverified" => t("목록 미확인", "catalog unverified"),
        _ => t("응답 대기", "no recent report"),
    }
}
pub(super) fn render(h: HWND, snapshot: Option<Snapshot>) {
    let combo = item(h, CHOOSE_MODEL);
    unsafe {
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
    }
    let ready = snapshot.is_some();
    for id in [CHOOSE_MODEL, MODEL_SAVE, MODEL_PUSH, MODEL_AUTO] {
        enable(h, id, ready)
    }
    check(h, MODEL_AUTO, false);
    set(h, MODEL_DETAILS, "");
    set(
        h,
        MODEL_STATES,
        t(
            "목록 확인을 누르면 기기별 설정 반영 상태를 확인할 수 있습니다.",
            "Load models to see your devices.",
        ),
    );
    if let Some(v) = snapshot.as_ref().map(|s| &s.group) {
        let pref = &v["preference"];
        check(h, MODEL_AUTO, pref["automatic"] == true);
        let original = t("내 모델 지정 해제 · 원래 설정", "Restore original model");
        let mut selected = if pref["model"].is_null() {
            0
        } else {
            usize::MAX
        };
        unsafe {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(original).as_ptr() as isize);
            for row in v["models"].as_array().into_iter().flatten() {
                let id = row["slug"].as_str().unwrap_or_default();
                let index = SendMessageW(combo, CB_ADDSTRING, 0, wide(id).as_ptr() as isize);
                if row["slug"] == pref["model"] {
                    selected = index as usize
                }
            }
            SendMessageW(combo, CB_SETCURSEL, selected, 0);
        }
        let statuses = v["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                let id = row["device"]
                    .as_str()
                    .filter(|s| admin::device_id(s))
                    .unwrap_or("—");
                let label = if row["current"] == true {
                    t("이 PC", "This PC")
                } else if id.starts_with("pcw") {
                    "WSL"
                } else if id.starts_with("pcl") {
                    "Linux"
                } else {
                    ""
                };
                format!(
                    "{label}  {id}   ·   {}",
                    state(row["state"].as_str().unwrap_or_default())
                )
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        set(h, MODEL_STATES, &statuses);
    }
    *GROUP.lock().unwrap() = snapshot;
    if ready {
        selection(h)
    }
}
pub(super) fn selection(h: HWND) {
    let index = unsafe { SendMessageW(item(h, CHOOSE_MODEL), CB_GETCURSEL, 0, 0) };
    let guard = GROUP.lock().unwrap();
    let Some(snapshot) = guard.as_ref() else {
        return;
    };
    let rows = &snapshot.group["models"];
    enable(h, MODEL_SAVE, index >= 0);
    let detail = if index < 0 {
        t(
            "기존 모델을 사용할 수 없습니다. 대체 모델을 선택하세요.",
            "Previous model unavailable. Choose a replacement.",
        )
        .into()
    } else if index == 0 {
        t(
            "이 기기 그룹의 모델 선택을 해제합니다.",
            "Remove the model override for my devices.",
        )
        .into()
    } else {
        let row = &rows[index as usize - 1];
        let context = row["context"]
            .as_u64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into());
        format!(
            "{}  {context}    ·    {}  {}",
            t("컨텍스트", "Context"),
            t("추론", "Reasoning"),
            row["reasoning"].as_str().unwrap_or("—")
        )
    };
    set(h, MODEL_DETAILS, &detail);
}
pub(super) fn action(h: HWND, id: i32) -> Result<()> {
    if id == MODEL_AUTO {
        return Ok(());
    }
    let p = client::load().context(t("먼저 이 PC를 연결하세요.", "Connect this PC first."))?;
    let key = identify(&p);
    let send = id == MODEL_PUSH;
    let mut write = None;
    if id == MODEL_SAVE || send {
        let (revision, model, auto) = {
            let guard = GROUP.lock().unwrap();
            let current = guard.as_ref().filter(|s| s.key == key).context(t(
                "연결이 바뀌었습니다. 목록을 다시 확인하세요.",
                "Profile changed. Reload models.",
            ))?;
            let v = &current.group;
            let pref = &v["preference"];
            let index = unsafe { SendMessageW(item(h, CHOOSE_MODEL), CB_GETCURSEL, 0, 0) };
            ensure!(
                index >= 0,
                "{}",
                t("먼저 모델을 선택하세요.", "Select a model first.")
            );
            let model = if index == 0 {
                None
            } else {
                Some(
                    v["models"][index as usize - 1]["slug"]
                        .as_str()
                        .context("Invalid model")?
                        .to_owned(),
                )
            };
            let auto = checked(h, MODEL_AUTO);
            if send {
                ensure!(
                    pref["model"] == serde_json::json!(model) && pref["automatic"] == auto,
                    "{}",
                    t(
                        "선택한 변경 사항을 먼저 저장하세요.",
                        "Save your selection first."
                    )
                );
            }
            (
                pref["revision"].as_u64().context("Invalid revision")?,
                model,
                auto,
            )
        };
        let target = model
            .as_deref()
            .unwrap_or(t("원래 설정", "Original setting"));
        let msg = if send {
            t(
                "내 기기에 현재 설정을 지금 요청할까요? 연결되지 않은 기기는 다음 연결 때 확인합니다.",
                "Request sync on my devices now? Offline devices will check when connected.",
            )
        } else if auto {
            t(
                "내 기기에 기본 모델과 자동 동기화를 적용할까요? 원본 OpenCodex의 공통 정책은 유지합니다.",
                "Save this preference and enable automatic sync for my devices?",
            )
        } else {
            t(
                "기본 모델을 저장하고 내 기기의 자동 반영을 끌까요? 구버전 클라이언트에는 수동 모드가 적용되지 않을 수 있습니다.",
                "Save and pause auto sync? Older clients may continue syncing.",
            )
        };
        if !confirm(h, &format!("{}  ·  {target}\n\n{msg}", p.url)) {
            return Ok(());
        }
        write = Some((revision, model, auto));
    }
    task(
        h,
        t(
            "내 모델 설정과 기기별 상태를 확인하고 있습니다.",
            "Reading models and device reports.",
        ),
        move || {
            let mut submitted = false;
            let mut outcome = None;
            if let Some((revision, model, auto)) = write {
                client::save_model_group(&p,revision,model.as_deref(),auto,send).map_err(|_|anyhow::anyhow!(t(
                "설정 저장을 확인할 수 없습니다. 목록을 다시 불러와 모델 사용 여부와 설정 번호를 확인하세요.",
                "Save not confirmed. Reload and check the model and revision.")))?;
                submitted = true;
                if auto || send {
                    outcome = client::sync_now(&p).ok()
                }
            }
            let v=client::model_group(&p).map_err(|_|anyhow::anyhow!(if submitted{
            t("서버 저장은 완료했습니다. 목록을 다시 불러와 기기 상태를 확인하세요.","Saved on server. Reload device reports.")
        }else{
            t("연결과 서버 버전을 확인하세요. 이전 Pod는 구성 업데이트가 필요합니다. 이 PC의 목록만 따로 갱신할 수 있습니다.",
               "Check the connection and Pod version. Upgrade an older Pod or refresh just this PC.")
        }))?;
            ensure!(identify(&client::load()?) == key, "Profile changed");
            let n = v["models"].as_array().context("Invalid catalog")?.len();
            let revision = v["preference"]["revision"]
                .as_u64()
                .context("Invalid preference")?;
            let note = if let Some(value) = outcome {
                state(value)
            } else if submitted {
                t("저장 완료 · 기기 결과 확인 필요", "Saved · check devices")
            } else {
                t("상태 조회", "Status")
            };
            let message = format!(
                "{note}    ·    {} {revision}    ·    {} {n}\r\n{}",
                t("설정", "Revision"),
                t("모델", "Models"),
                t(
                    "파일 반영 후에는 새 Codex 세션에서 확인하세요. 다른 기기의 결과는 ‘목록 확인’으로 다시 읽습니다.",
                    "Check a new Codex session after file sync. Reload to see device acknowledgements."
                )
            );
            Ok((message, Next::ModelGroup(Snapshot { key, group: v })))
        },
    );
    Ok(())
}
