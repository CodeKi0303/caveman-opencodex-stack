//! Install the optional, pinned offline server image in the Pod owner's store.
use crate::{admin, native::t, ssh};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Seek},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    process::{Child, Stdio},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(crate) const TAG: &str = "localhost/caveman-stack:v2.0.0-personal.1";
const ARCHIVE_SHA256: &str = "86a1fd4ee3780ed3c51e31f24766c90cd7441c8c52ac52da10a8bab7bbb73c31";
const ARCHIVE_SIZE: u64 = 454_062_080;

// as_owner changes to the owner's home and sets up the user session.
// Only request the archive when both the tag and exact image ID are absent.
const LOAD: &str = r#"
if [ "$uid" = 0 ]; then
    # Match cavectl's system-mode Podman store, regardless of SSH overrides.
    podman() {
        /usr/bin/env -i HOME=/root USER=root PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C /usr/bin/podman "$@"
    }
fi
tag=localhost/caveman-stack:v2.0.0-personal.1
expected=db34b776e7e0cb0fa9fa446f46d41d41ff276a64234c200285685af0d3318f1f
present() {
    podman image exists "$1" </dev/null >/dev/null 2>&1
    rc=$?
    [ "$rc" -le 1 ] || exit 81
    return "$rc"
}
verify_tag() {
    actual=$(podman image inspect --format "{{.Id}}" "$tag" </dev/null) || exit 81
    [ "${actual#sha256:}" = "$expected" ] || exit 82
}
if present "$tag"; then
    verify_tag
    printf R
    exit 0
fi
if ! present "$expected"; then
    archive=$(mktemp "$HOME/.caveman-image.XXXXXXXX") || exit 83
    trap 'rm -f -- "$archive"' EXIT
    printf U
    cat > "$archive" || exit 83
    digest=$(sha256sum "$archive") || exit 83
    [ "${digest%% *}" = "$1" ] || exit 84
    # A second installation may have finished while the archive was in transit.
    if ! present "$tag" && ! present "$expected"; then
        podman load --input "$archive" >/dev/null || exit 85
    fi
else
    printf R
fi
if ! present "$tag"; then
    podman tag "$expected" "$tag" >/dev/null || exit 85
fi
verify_tag
"#;

fn upload_if_requested(child: &mut Child) -> Result<()> {
    let invalid_reply = t(
        "서버 이미지 확인 응답을 읽지 못했습니다.",
        "Could not read the server image check result.",
    );
    let mut signal = [0];
    let mut reader = child.stdout.take().context(invalid_reply)?;
    reader.read_exact(&mut signal).context(invalid_reply)?;
    if signal == *b"R" {
        return Ok(());
    }
    ensure!(signal == *b"U", invalid_reply);
    let writer = child.stdin.as_mut().context(invalid_reply)?;
    let missing = t(
        "ControlRoom.exe와 같은 폴더에 배포본의 server.oci.tar를 두세요.",
        "Place the bundled server.oci.tar next to ControlRoom.exe.",
    );
    let invalid = t(
        "서버 이미지 검증 실패. 같은 배포본에서 server.oci.tar를 다시 추출하세요.",
        "Image verification failed. Extract server.oci.tar again from this release.",
    );
    #[cfg(test)]
    let path = std::path::PathBuf::from(std::env::var_os("CAVEMAN_TEST_BUNDLE").context(missing)?)
        .join("server.oci.tar");
    #[cfg(not(test))]
    let path = std::env::current_exe()
        .context(missing)?
        .with_file_name("server.oci.tar");
    // Keep the same handle open from validation through transfer, denying writes.
    let mut archive = File::options()
        .read(true)
        .share_mode(0)
        .open(path)
        .context(missing)?;
    ensure!(
        archive.metadata().context(invalid)?.len() == ARCHIVE_SIZE,
        invalid
    );
    let mut hash = Sha256::new();
    io::copy(&mut archive, &mut hash).context(invalid)?;
    ensure!(format!("{:x}", hash.finalize()) == ARCHIVE_SHA256, invalid);
    archive.rewind().context(invalid)?;
    let sent = io::copy(&mut archive, writer).context(t(
        "이미지 전송이 중단됐습니다. SSH 연결과 서버 여유 공간을 확인하세요.",
        "Image transfer interrupted. Check SSH connectivity and free space on the server.",
    ))?;
    ensure!(sent == ARCHIVE_SIZE, invalid);
    Ok(())
}

pub fn load_image(host: &str, owner: &str) -> Result<()> {
    ensure!(
        admin::destination(host),
        t("SSH 주소를 확인하세요.", "Check the SSH host.")
    );
    let command = format!("{} {ARCHIVE_SHA256}", ssh::as_owner(owner, LOAD)?);
    let connection = t(
        "SSH 연결과 Pod 소유자 계정을 확인하세요.",
        "Check the SSH connection and the Pod owner account.",
    );
    let mut child = ssh::openssh("ssh.exe", host)?
        .args(["-T", "--", host, &command])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(connection)?;
    // Closing stdin on every path lets the remote process clean up a partial file.
    let transfer = upload_if_requested(&mut child);
    drop(child.stdin.take());
    let status = child.wait().context(connection)?;
    match status.code() {
        Some(0) => transfer,
        Some(122) => bail!(t(
            "SSH 계정이 달라졌습니다. 서버 준비에서 다시 연결하세요.",
            "The SSH login changed. Reconnect in Server setup.",
        )),
        Some(81) => bail!(t(
            "Pod 소유자의 Podman 설치와 이미지 저장소를 확인하세요.",
            "Check Podman and its image store for the Pod owner.",
        )),
        Some(82) => bail!(t(
            "서버의 v2.0.0-personal.1 태그가 다른 이미지를 가리킵니다. 사용할 이미지 태그를 직접 지정하세요.",
            "The server's v2.0.0-personal.1 tag points to a different image. Specify another tag.",
        )),
        Some(84) if transfer.is_err() => transfer,
        Some(83..=85) => bail!(t(
            "서버 이미지 준비 실패. Pod 소유자의 디스크 여유 공간과 Podman 상태를 확인하세요.",
            "Could not load the image. Check the Pod owner's disk space and Podman status.",
        )),
        _ => bail!(connection),
    }
}

#[cfg(test)]
mod bundled_upgrade {
    use super::*;
    #[test]
    #[ignore = "explicitly requested maintenance of a running test Pod with backup and graceful drain"]
    fn test_pod_upgrade() -> Result<()> {
        let host = std::env::var("CAVEMAN_TEST_SSH")?;
        let user = std::env::var("CAVEMAN_TEST_OWNER")?;
        let pod = std::env::var("CAVEMAN_TEST_POD")?;
        ensure!(std::env::var("CAVEMAN_DEPLOY_VERSION")? == format!("{host}/{user}/{pod}/{TAG}"));
        ensure!(
            admin::destination(&host)
                && !user.is_empty()
                && admin::owner(&user)
                && admin::pod(&pod)
        );
        let before = ssh::pods(&host, &user)?
            .into_iter()
            .find(|p| p.name == pod && p.active)
            .context("Target not running")?;
        let local = caveman_client::load()?;
        ensure!(local.url == before.endpoint() && before.fingerprint.is_some());
        load_image(&host, &user)?;
        println!("Verified new image, checking identity before upgrade");
        let refreshed = ssh::pods(&host, &user)?
            .into_iter()
            .find(|p| p.name == pod)
            .context("Target changed")?;
        ensure!(before == refreshed);
        let command = admin::command(admin::Action::Update, &pod, "", TAG, false)
            .context("Invalid upgrade")?;
        let after = ssh::pod_operation(&host, &user, &command, admin::Action::Update, &pod)?;
        ensure!(before == after);
        let scope = caveman_client::remote_pc::scope(&local)?;
        ensure!(scope.can_enroll && scope.devices.contains(&local.name));
        println!("Active Pod, original identity and authenticated registration endpoint verified.");
        Ok(())
    }
}
