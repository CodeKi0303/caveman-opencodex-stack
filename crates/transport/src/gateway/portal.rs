use super::*;
use crate::{catalog, web};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http::Method;
use rand::{RngCore, rngs::OsRng};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::HashMap, time::Instant};
use tokio::sync::Mutex;

type Result<T> = std::result::Result<T, StatusCode>;
const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const AUTH: StatusCode = StatusCode::UNAUTHORIZED;
const WAIT: u64 = 120;
const SESSION_LIFE: u64 = 8 * 3600;

#[derive(Default)]
pub(super) struct Portal {
    sessions: Mutex<HashMap<String, Session>>,
    reports: Mutex<HashMap<String, (Instant, Report)>>,
    changes: Mutex<()>,
}

struct Session {
    expires: Instant,
    access: Access,
}

#[derive(Clone)]
enum Access {
    Pending(String),
    Approved {
        digest: String,
        device: String,
        member: String,
    },
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct Preference {
    revision: u64,
    // Require an explicit null to reset, so a missing or misspelled field
    // cannot silently overwrite a user's existing preference.
    #[serde(deserialize_with = "required_model")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested: Option<u64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    revision: u64,
    #[serde(deserialize_with = "required_model")]
    model: Option<String>,
    automatic: bool,
    sync_now: bool,
}
impl Preference {
    fn legacy(&self) -> Value {
        json!({"revision":self.revision,"model":self.model})
    }
    fn policy(&self) -> Value {
        json!({"revision":self.revision,"model":self.model,"automatic":self.automatic.unwrap_or(true),
            "sync_now":self.requested==Some(self.revision)})
    }
}
fn required_model<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    Deserialize::deserialize(d)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    revision: u64,
    state: String,
    platform: String,
    #[serde(default)]
    catalog: Option<String>,
}

fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

async fn parse<T: DeserializeOwned>(req: Request) -> Result<T> {
    serde_json::from_slice(&web::body(req).await?).map_err(|_| BAD)
}
fn ok(data: Value) -> Response {
    json_response(StatusCode::OK, data)
}

impl Portal {
    async fn start(&self) -> Result<Response> {
        let mut sessions = self.sessions.lock().await;
        let now = Instant::now();
        sessions.retain(|_, v| v.expires > now);
        if sessions.len() >= 512
            || sessions
                .values()
                .filter(|s| matches!(s.access, Access::Pending(_)))
                .count()
                >= 128
        {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        // A 50-bit human code binds an unprivileged browser to the device
        // approving it. Only possession of the 256-bit session can use it.
        let mut bytes = [0u8; 32];
        OsRng.try_fill_bytes(&mut bytes).map_err(|_| UNAVAILABLE)?;
        let session = Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes));
        let mut random = [0u8; 10];
        OsRng.try_fill_bytes(&mut random).map_err(|_| UNAVAILABLE)?;
        let code: String = random
            .iter()
            .map(|b| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789"[(b & 31) as usize] as char)
            .collect();
        let lookup = hash(&code);
        if sessions
            .values()
            .any(|s| matches!(&s.access,Access::Pending(v) if *v==lookup))
        {
            return Err(UNAVAILABLE);
        }
        sessions.insert(
            hash(&session),
            Session {
                expires: now + Duration::from_secs(WAIT),
                access: Access::Pending(lookup),
            },
        );
        Ok(ok(
            json!({"session":session.as_str(),"code":code,"seconds":WAIT}),
        ))
    }
    async fn approve(&self, req: Request, id: Identity) -> Result<Response> {
        let Approval { code } = parse(req).await?;
        if code.len() != 10
            || !code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(BAD);
        }
        let lookup = hash(&code);
        let mut sessions = self.sessions.lock().await;
        let now = Instant::now();
        let session = sessions
            .values_mut()
            .find(|s| s.expires > now && matches!(&s.access,Access::Pending(v) if *v==lookup))
            .ok_or(AUTH)?;
        session.access = Access::Approved {
            digest: id.digest,
            device: id.device,
            member: id.member,
        };
        session.expires = now + Duration::from_secs(SESSION_LIFE);
        Ok(ok(json!({"approved":true})))
    }
}

impl State {
    pub(super) async fn personal(&self, req: Request, identity: Option<Identity>) -> Response {
        let _active = self.active.enter();
        if self.maintenance().await {
            return fail(UNAVAILABLE);
        }
        match if let Some(id) = identity {
            self.device_api(req, id).await
        } else {
            self.web_api(req).await
        } {
            Ok(v) => v,
            Err(e) => fail(e),
        }
    }
    async fn device_api(&self, req: Request, id: Identity) -> Result<Response> {
        web::simple(&req)?;
        if req.headers().contains_key(header::ORIGIN)
            || req.headers().contains_key("sec-fetch-site")
        {
            return Err(StatusCode::FORBIDDEN);
        }
        match (req.method(), req.uri().path()) {
            (&Method::GET, "/v1/codex/remote-pcs") => self.remote_scope(&id).await,
            (&Method::POST, "/v1/codex/remote-pcs/enroll") if !id.remote => {
                self.enroll_pc(&id, parse(req).await?).await
            }
            (&Method::POST, "/v1/codex/remote-pcs/revoke") if !id.remote => {
                self.revoke_pc(&id, parse(req).await?).await
            }
            _ if id.remote
                && !matches!(
                    req.uri().path(),
                    "/v1/codex/preference" | "/v1/codex/status" | "/v1/codex/sync"
                ) =>
            {
                Err(StatusCode::FORBIDDEN)
            }
            (&Method::POST, "/v1/codex/authorize") => self.portal.approve(req, id).await,
            (&Method::GET, "/v1/codex/preference") => {
                Ok(ok(self.preference(&id.member).await?.legacy()))
            }
            (&Method::GET, "/v1/codex/sync") => Ok(ok(self.preference(&id.member).await?.policy())),
            (&Method::GET, "/v1/codex/group") if !id.remote => self.group_state(&id).await,
            (&Method::POST, "/v1/codex/group") if !id.remote => {
                let selection: Selection = parse(req).await?;
                self.write_preference(id, selection, true).await
            }
            (&Method::POST, "/v1/codex/status") => {
                let report: Report = parse(req).await?;
                if !matches!(
                    report.state.as_str(),
                    "applied" | "waiting" | "conflict" | "unavailable"
                ) || !matches!(report.platform.as_str(), "windows" | "linux")
                    || report
                        .catalog
                        .as_deref()
                        .is_some_and(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(BAD);
                }
                if self.preference(&id.member).await?.revision != report.revision {
                    return Err(StatusCode::CONFLICT);
                }
                let mut reports = self.portal.reports.lock().await;
                reports.retain(|_, (time, _)| time.elapsed() < Duration::from_secs(90));
                reports.insert(id.digest, (Instant::now(), report));
                Ok(ok(json!({"received":true})))
            }
            _ => Err(StatusCode::NOT_FOUND),
        }
    }
    fn preference_path(&self, member: &str) -> Result<PathBuf> {
        Ok(self
            .config
            .catalog
            .parent()
            .ok_or(UNAVAILABLE)?
            .join("preferences")
            .join(format!("{}.json", hash(member))))
    }
    async fn preference(&self, member: &str) -> Result<Preference> {
        let path = self.preference_path(member)?;
        match fs::symlink_metadata(&path).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Preference::default()),
            Ok(meta) if meta.is_file() && meta.len() < 4096 => {
                serde_json::from_slice(&fs::read(path).await.map_err(|_| UNAVAILABLE)?)
                    .map_err(|_| UNAVAILABLE)
            }
            _ => Err(UNAVAILABLE),
        }
    }
    async fn models(&self) -> Result<Vec<Value>> {
        let cfg = &self.config;
        let data = self
            .catalog
            .current(
                &self.client,
                format!("{}/v1/models", cfg.opencodex),
                &cfg.client_version,
                cfg.catalog.clone(),
            )
            .await
            .ok_or(UNAVAILABLE)?;
        let raw: Value = serde_json::from_slice(&data).map_err(|_| UNAVAILABLE)?;
        let list: Vec<Value> = raw["models"]
            .as_array()
            .ok_or(UNAVAILABLE)?
            .iter()
            .filter_map(|model| {
                let slug = model["slug"].as_str()?;
                if !crate::valid_model_slug(slug)
                    || model["supported_in_api"] == false
                    || matches!(model["visibility"].as_str(), Some("hide" | "hidden"))
                {
                    return None;
                }
                let name = model["display_name"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && s.len() <= 256)
                    .unwrap_or(slug);
                Some(json!({"slug":slug,"name":name}))
            })
            .collect();
        if list.is_empty() {
            return Err(UNAVAILABLE);
        }
        Ok(list)
    }
    async fn save_preference(&self, id: Identity, req: Request) -> Result<Response> {
        let form: Preference = parse(req).await?;
        if form.automatic.is_some() || form.requested.is_some() {
            return Err(BAD);
        }
        self.write_preference(
            id,
            Selection {
                revision: form.revision,
                model: form.model,
                automatic: true,
                sync_now: false,
            },
            false,
        )
        .await
    }
    async fn write_preference(
        &self,
        id: Identity,
        selection: Selection,
        native: bool,
    ) -> Result<Response> {
        let mut next = Preference {
            revision: selection.revision,
            model: selection.model,
            ..Default::default()
        };
        if let Some(ref slug) = next.model
            && (!crate::valid_model_slug(slug)
                || !self.models().await?.iter().any(|m| m["slug"] == *slug))
        {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        let _lock = self.portal.changes.lock().await;
        // Including the catalog download, a save can take several seconds.
        // Re-check revocation and group membership just before committing.
        let latest = identify(&self.config.devices, id.digest, Role::Models)
            .await?
            .ok_or(AUTH)?;
        if latest.member != id.member || latest.device != id.device {
            return Err(AUTH);
        }
        let current = self.preference(&id.member).await?;
        if next.revision != current.revision {
            return Err(StatusCode::CONFLICT);
        }
        next.revision = next.revision.checked_add(1).ok_or(UNAVAILABLE)?;
        next.automatic = if native {
            Some(selection.automatic)
        } else {
            current.automatic
        };
        next.requested = selection.sync_now.then_some(next.revision);
        let path = self.preference_path(&id.member)?;
        let bytes = serde_json::to_vec(&next).map_err(|_| UNAVAILABLE)?;
        tokio::task::spawn_blocking(move || catalog::publish(path, bytes.into()))
            .await
            .map_err(|_| UNAVAILABLE)?
            .map_err(|_| UNAVAILABLE)?;
        Ok(ok(if native { next.policy() } else { next.legacy() }))
    }
    async fn group_state(&self, id: &Identity) -> Result<Response> {
        // Never take a device/member name from the caller. Revalidate the
        // controlling credential and every issued seat before reporting them.
        let pref = self.preference(&id.member).await?;
        let devices = self.group_devices(id).await?;
        let reports = self.portal.reports.lock().await;
        let states:Vec<_>=devices.into_iter().map(|(device,digest)|{
            let row=reports.get(&digest).filter(|(t,_)|t.elapsed()<Duration::from_secs(90));
            let (state,revision,catalog)=match row {
                None=>("offline",None,None),
                Some((_,r))=>(if r.revision!=pref.revision{"pending"}else{r.state.as_str()},
                    Some(r.revision),r.catalog.as_deref()),
            };
            json!({"device":device,"current":id.device==device,"state":state,"revision":revision,"catalog":catalog})
        }).collect();
        Ok(ok(json!({"preference":pref.policy(),"devices":states})))
    }
    async fn web_api(&self, req: Request) -> Result<Response> {
        if let Some(response) = web::check(&req, "https")? {
            return Ok(response);
        }
        if req.uri().path() == "/opencodex/start" {
            let _: HashMap<String, ()> = parse(req).await?;
            return self.portal.start().await;
        }
        let session = hash(
            single(req.headers(), web::SESSION)
                .filter(|s| s.len() == 43)
                .ok_or(AUTH)?,
        );
        let access = {
            let mut sessions = self.portal.sessions.lock().await;
            if req.uri().path() == "/opencodex/logout" {
                sessions.remove(&session);
                return Ok(ok(json!({"closed":true})));
            }
            sessions
                .get(&session)
                .filter(|s| s.expires > Instant::now())
                .ok_or(AUTH)?
                .access
                .clone()
        };
        let Access::Approved {
            digest,
            device,
            member,
        } = access
        else {
            if req.uri().path() == "/opencodex/me" {
                return Ok(json_response(StatusCode::ACCEPTED, json!({"pending":true})));
            }
            return Err(AUTH);
        };
        let id = identify(&self.config.devices, digest, Role::Models)
            .await?
            .ok_or(AUTH)?;
        if id.device != device || id.member != member {
            return Err(AUTH);
        }
        match req.uri().path() {
            "/opencodex/me" => {
                let pref = self.preference(&id.member).await?;
                let reports = self.portal.reports.lock().await;
                let list:Vec<Value>=id.devices.iter().map(|(name,hash)|{
                    let (platform,state)=match reports.get(hash).filter(|(t,_)|t.elapsed()<Duration::from_secs(90)) {
                        None=>("","offline"),
                        Some((_,r))=>(r.platform.as_str(),if r.revision==pref.revision {r.state.as_str()} else {"pending"}),
                    };
                    json!({"device":name,"platform":platform,"state":state,"current":name==&id.device})
                }).collect();
                Ok(ok(json!({"preference":pref.legacy(),"devices":list})))
            }
            "/opencodex/models" => Ok(ok(json!({"models":self.models().await?}))),
            "/opencodex/save" => self.save_preference(id, req).await,
            _ => Err(StatusCode::NOT_FOUND),
        }
    }
}
