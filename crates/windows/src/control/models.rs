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
        "conflict" => t("설정 충돌", "settings conflict"),
        "error" => t("파일 또는 동기화 오류", "sync error"),
        "unavailable" => t("모델 목록 확인 필요", "model unavailable"),
        "unverified" => t("목록 미확인", "catalog unverified"),
        _ => t("응답 대기", "no recent report"),
    }
}
/// Display only known field names and actions. Never display the file contents,
/// private path, header values or raw errors received from a remote machine.
pub(super) fn reason(code: &str) -> &'static str {
    match code {
        "model" => t(
            "기본 모델(model)이 Hub가 기록한 값과 다릅니다.",
            "The default model differs from Hub’s saved value.",
        ),
        "profile_model" => t(
            "활성 프로필의 model 값이 다릅니다.",
            "The active profile’s model differs.",
        ),
        "profile" => t(
            "활성 Codex 프로필이 바뀌었습니다. 기존 프로필로 돌아온 뒤 동기화하세요.",
            "The Codex profile changed. Switch back before syncing.",
        ),
        "model_provider" => t(
            "모델 공급자(model_provider)가 다릅니다.",
            "The model_provider setting differs.",
        ),
        "profile_provider" => t(
            "활성 프로필의 model_provider 값이 다릅니다.",
            "The profile’s model_provider differs.",
        ),
        "model_catalog_json" => t(
            "모델 목록 경로(model_catalog_json)가 다릅니다.",
            "The model_catalog_json path differs.",
        ),
        "profile_catalog" => t(
            "활성 프로필의 model_catalog_json 경로가 다릅니다.",
            "The profile’s model_catalog_json path differs.",
        ),
        "openai_base_url" => t(
            "브리지 주소(openai_base_url)가 다릅니다.",
            "The openai_base_url bridge address differs.",
        ),
        "compression" => t(
            "요청 압축 설정(enable_request_compression)이 다릅니다.",
            "The enable_request_compression setting differs.",
        ),
        "profile_compression" => t(
            "활성 프로필의 요청 압축 설정이 다릅니다.",
            "The profile’s compression setting differs.",
        ),
        "mcp_servers.caveman" => t(
            "Caveman MCP 연결 설정(mcp_servers.caveman)이 다릅니다.",
            "The mcp_servers.caveman connection settings differ.",
        ),
        "revision" => t(
            "기기와 서버의 모델 설정 번호가 맞지 않습니다. 서버 기본 모델을 먼저 확인하세요.",
            "Device and server revisions disagree. Check the server model first.",
        ),
        "active_changed" => t(
            "활성 연결이 바뀌었습니다. 기기를 다시 선택하세요.",
            "The active connection changed. Select the device again.",
        ),
        "lock" => t(
            "설정 폴더를 잠글 수 없습니다. 접근 권한과 실행 중인 작업을 확인하세요.",
            "Cannot lock settings. Check permissions and running jobs.",
        ),
        "journal" => t(
            "Hub의 관리 기록(managed.json)을 읽거나 저장할 수 없습니다.",
            "Hub cannot read or save managed.json.",
        ),
        "config_read" => t(
            "config.toml을 읽을 수 없습니다. 경로와 읽기 권한을 확인하세요.",
            "Cannot read config.toml. Check its path and permissions.",
        ),
        "config_missing" => t(
            "관리 중인 config.toml을 찾을 수 없습니다. Codex 연결을 확인하세요.",
            "Managed config.toml is missing. Check the Codex connection.",
        ),
        "config_parse" => t(
            "config.toml 문법 오류입니다. 파일을 수정한 뒤 다시 시도하세요.",
            "Fix invalid TOML in config.toml before syncing.",
        ),
        "config_write" => t(
            "config.toml을 저장하지 못했습니다. 쓰기 권한과 파일 잠금을 확인하세요.",
            "Cannot save config.toml. Check write permission and file locks.",
        ),
        "catalog_write" => t(
            "모델 목록 파일을 저장하지 못했습니다. 저장 공간과 권한을 확인하세요.",
            "Cannot save the catalog. Check disk space and permissions.",
        ),
        "concurrent_edit" => t(
            "동기화 도중 설정이 바뀌었습니다. 편집을 마치고 다시 시도하세요.",
            "Settings changed during sync. Finish editing and try again.",
        ),
        "backup" => t(
            "백업을 만들 수 없어 덮어쓰지 않았습니다. 저장 공간과 권한을 확인하세요.",
            "No overwrite. Backup failed. Check disk space and permissions.",
        ),
        "client_update" => t(
            "기기 설정의 ‘설치 및 연결…’로 연결 도구를 갱신하세요.",
            "Update the client using Install and link in Device settings.",
        ),
        "unavailable" => t(
            "모델 목록을 불러오지 못했거나 선택한 모델이 없습니다.",
            "Catalog unavailable or selected model missing.",
        ),
        "pending" => t(
            "이 PC를 동기화한 뒤 상태를 새로고침하세요.",
            "Sync this PC and refresh the status.",
        ),
        "waiting" => t(
            "Codex 연결 상태와 적용 대기 중인 설정을 확인하세요.",
            "Check the Codex connection and pending settings.",
        ),
        "applied" => t(
            "새 Codex 세션에서 변경된 설정을 사용합니다.",
            "New Codex sessions use the synced settings.",
        ),
        "conflict" | "managed_field" => t(
            "Hub 관리 설정이 일치하지 않습니다. 기기 설정에서 다시 확인하세요.",
            "Managed settings differ. Check Device settings for details.",
        ),
        _ => t(
            "동기화 원인을 확인하지 못했습니다. Pod 연결과 기기 상태를 확인하세요.",
            "Check the Pod connection and device status.",
        ),
    }
}

pub(super) fn sync_device(h: HWND, force: bool) -> Result<()> {
    let p = client::load()?;
    let key = identify(&p);
    let refresh = matches!(PAGE.load(Ordering::Relaxed), MODEL_EDITOR | PERSONAL);
    let mut expected = None;
    if force {
        ensure!(client::is_applied()?, "{}", reason("waiting"));
        let mut target = t("서버에 저장된 내 기본 모델", "My saved server preference").to_owned();
        if let Some(group) = display_group() {
            let pref = &group["preference"];
            let rev = pref["revision"]
                .as_u64()
                .context("Invalid model revision")?;
            let model = pref["model"].as_str().map(str::to_owned);
            target = format!(
                "{}  ·  #{}",
                model
                    .as_deref()
                    .unwrap_or(t("원래 모델 설정", "Original model")),
                rev
            );
            expected = Some((rev, model));
        }
        if !confirm(
            h,
            &format!(
                "{} · {}\n{}\n{}\n\n{}",
                t("이 PC", "This PC"),
                p.name,
                p.url,
                target,
                t(
                    "이 PC만 강제 동기화할까요? 현재 설정과 관리 기록을 sync-backups에 백업한 뒤 모델과 Hub 관리 항목을 덮어씁니다. 기본 모델 지정이 해제된 경우 연결 전 모델로 복원합니다. 다른 기기는 변경하지 않습니다.",
                    "Force sync this PC only? Back up settings and the journal in sync-backups, then replace the model and Hub-managed fields. A cleared server choice restores the original model. Other devices are unchanged."
                )
            ),
        ) {
            return Ok(());
        }
    }
    task(
        h,
        t(
            "이 PC의 모델 설정을 확인하고 있습니다.",
            "Checking model settings on this PC.",
        ),
        move || {
            ensure!(
                identify(&client::load()?) == key,
                "{}",
                reason("active_changed")
            );
            if !force && !client::is_applied()? {
                let n = client::sync(&p)?;
                return Ok((
                    format!(
                        "{} {n} · {}",
                        t("모델", "Models"),
                        t(
                            "목록만 갱신됨 · Codex 연결 전",
                            "Catalog only · Codex not connected"
                        )
                    ),
                    Next::Stay,
                ));
            }
            let outcome = if force {
                client::force_sync(&p, expected.as_ref().map(|(r, m)| (*r, m.as_deref())))
            } else {
                client::sync_detailed(&p)
            }
            .context(t(
                "Pod 연결과 최신 모델 설정을 확인하고 다시 시도하세요.",
                "Check the Pod and the latest preference and try again.",
            ))?;
            ensure!(
                outcome.state == "applied",
                "{} · {}",
                state(outcome.state),
                reason(outcome.reason.unwrap_or(outcome.state))
            );
            let msg = if force {
                t(
                    "이 PC 강제 동기화 완료 · 백업 폴더 sync-backups · 새 Codex 세션에서 확인하세요.",
                    "Force sync complete. Backups in sync-backups. Open a new Codex session.",
                )
            } else {
                reason("applied")
            };
            let next = if refresh && let Ok(group) = client::model_group(&p) {
                Next::ModelGroup(Snapshot { key, group })
            } else {
                Next::Stay
            };
            Ok((msg.into(), next))
        },
    );
    Ok(())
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
                    outcome = client::sync_detailed(&p).ok()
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
                value
                    .reason
                    .map(reason)
                    .unwrap_or_else(|| state(value.state))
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
