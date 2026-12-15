//! User-scoped device enrollment. No SSH, issuer access or admin secrets are
//! required on the controlling PC. Revoking the issuing device revokes children.
use super::*;
use rand::{RngCore, rngs::OsRng};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

type Result<T> = std::result::Result<T, StatusCode>;
const FAIL: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
const DENY: StatusCode = StatusCode::FORBIDDEN;
const CONFLICT: StatusCode = StatusCode::CONFLICT;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seat {
    device: String,
    parent: String,
    issuer: String,
    member: String,
    digest: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Enroll {
    platform: String,
    digest: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revoke {
    device: String,
}

fn member_tag(s: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("caveman-remote-account-v1\0{s}"))
    )
}
fn digest_string(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn valid_child(name: &str) -> bool {
    name.strip_prefix("pcw")
        .or_else(|| name.strip_prefix("pcl"))
        .is_some_and(|tail| tail.len() == 24 && tail.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn response(value: Value) -> Response {
    json_response(StatusCode::OK, value)
}

impl State {
    fn seats_file(&self) -> Result<PathBuf> {
        Ok(self
            .config
            .catalog
            .parent()
            .ok_or(FAIL)?
            .join("remote-pcs-v1.json"))
    }
    async fn seats(&self) -> Result<Vec<Seat>> {
        let path = self.seats_file()?;
        match fs::symlink_metadata(&path).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Ok(m) if m.is_file() && m.len() <= 4 * 1024 * 1024 => (),
            _ => return Err(FAIL),
        }
        let bytes = fs::read(path).await.map_err(|_| FAIL)?;
        let rows: Vec<Seat> = serde_json::from_slice(&bytes).map_err(|_| FAIL)?;
        let mut ids = HashSet::new();
        let mut hashes = HashSet::new();
        for row in &rows {
            if !valid_child(&row.device)
                || !ids.insert(&row.device)
                || !hashes.insert(&row.digest)
                || !digest_string(&row.digest)
                || !digest_string(&row.issuer)
                || !digest_string(&row.member)
                || row.parent.is_empty()
            {
                return Err(FAIL);
            }
        }
        Ok(rows)
    }
    async fn save_seats(&self, seats: Vec<Seat>) -> Result<()> {
        let path = self.seats_file()?;
        let bytes = serde_json::to_vec(&seats).map_err(|_| FAIL)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(StatusCode::INSUFFICIENT_STORAGE);
        }
        tokio::task::spawn_blocking(move || crate::catalog::publish(path, bytes.into()))
            .await
            .map_err(|_| FAIL)?
            .map_err(|_| FAIL)
    }
    async fn issuer(&self, id: &Identity) -> Result<Identity> {
        let live = identify(&self.config.devices, id.digest.clone(), Role::Models)
            .await?
            .ok_or(DENY)?;
        if id.remote || id.member != live.member || id.device != live.device {
            return Err(DENY);
        }
        Ok(live)
    }
    pub(super) async fn model_identity(&self, key: &str) -> Result<Option<Identity>> {
        if key.len() != 49 || !key.starts_with("cvpc1_") {
            return authenticate(&self.config.devices, key, Role::Models).await;
        }
        if !key[6..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Ok(None);
        }
        let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
        let rows = self.seats().await?;
        let Some(s) = rows
            .iter()
            .find(|s| bool::from(s.digest.as_bytes().ct_eq(digest.as_bytes())))
        else {
            return Ok(None);
        };
        let Some(parent) = identify(&self.config.devices, s.issuer.clone(), Role::Models).await?
        else {
            return Ok(None);
        };
        if parent.device != s.parent
            || member_tag(&parent.member) != s.member
            || parent.devices.iter().any(|(id, _)| id == &s.device)
        {
            return Ok(None);
        }
        Ok(Some(Identity {
            device: s.device.clone(),
            member: parent.member,
            digest,
            devices: vec![],
            remote: true,
        }))
    }
    pub(super) async fn group_devices(&self, id: &Identity) -> Result<Vec<(String, String)>> {
        let current = self.issuer(id).await?;
        let mut members = current.devices.clone();
        let group = member_tag(&current.member);
        for seat in self.seats().await? {
            if seat.member == group
                && current
                    .devices
                    .iter()
                    .any(|(parent, hash)| parent == &seat.parent && hash == &seat.issuer)
                && !members.iter().any(|(device, _)| device == &seat.device)
            {
                members.push((seat.device, seat.digest));
            }
        }
        Ok(members)
    }
    pub(super) async fn remote_scope(&self, id: &Identity) -> Result<Response> {
        let group = member_tag(&id.member);
        let mut eligible = vec![];
        if !id.remote {
            eligible.extend(
                self.group_devices(id)
                    .await?
                    .into_iter()
                    .map(|(name, _)| name),
            );
        }
        Ok(response(
            json!({"scope":group,"device":id.device,"can_enroll":!id.remote,"devices":eligible}),
        ))
    }
    pub(super) async fn enroll_pc(&self, id: &Identity, req: Enroll) -> Result<Response> {
        if !digest_string(&req.digest) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let prefix = match req.platform.as_str() {
            "wsl" => "pcw",
            "linux" => "pcl",
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        let _hold = self.pc_updates.lock().await;
        let parent = self.issuer(id).await?;
        let group = member_tag(&parent.member);
        let mut entries = self.seats().await?;
        if entries.iter().filter(|r| r.member == group).count() >= 64 {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let db: Devices =
            serde_json::from_slice(&fs::read(&self.config.devices).await.map_err(|_| FAIL)?)
                .map_err(|_| FAIL)?;
        if entries.iter().any(|s| s.digest == req.digest)
            || db.devices.iter().any(|d| {
                d.sha256.eq_ignore_ascii_case(&req.digest)
                    || d.admin_sha256
                        .as_deref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(&req.digest))
            })
        {
            return Err(CONFLICT);
        }
        let mut bytes = [0u8; 12];
        OsRng.try_fill_bytes(&mut bytes).map_err(|_| FAIL)?;
        let mut name = prefix.to_owned();
        for byte in bytes {
            use std::fmt::Write;
            write!(name, "{byte:02x}").map_err(|_| FAIL)?;
        }
        if entries.iter().any(|s| s.device == name) || db.devices.iter().any(|d| d.id == name) {
            return Err(CONFLICT);
        }
        entries.push(Seat {
            device: name.clone(),
            parent: parent.device,
            issuer: parent.digest,
            member: group.clone(),
            digest: req.digest,
        });
        self.save_seats(entries).await?;
        Ok(response(json!({"device":name,"scope":group,"admin":false})))
    }
    pub(super) async fn revoke_pc(&self, id: &Identity, req: Revoke) -> Result<Response> {
        if !valid_child(&req.device) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let _hold = self.pc_updates.lock().await;
        let parent = self.issuer(id).await?;
        let group = member_tag(&parent.member);
        let mut entries = self.seats().await?;
        let n = entries.len();
        entries.retain(|s| s.device != req.device || s.member != group);
        if n == entries.len() {
            return Err(StatusCode::NOT_FOUND);
        }
        self.save_seats(entries).await?;
        Ok(response(json!({"revoked":true})))
    }
}
