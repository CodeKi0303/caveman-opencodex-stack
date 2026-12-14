//! Save the already issued, encrypted connection file. A failed copy can be
//! retried independently of issuance, without the file password.
use crate::{admin, native::t, ssh};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Stdio,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

// Same envelope limits as caveman_client::open. Import authenticates the ciphertext.
const MAX_FILE: u64 = 128 * 1024;

fn publish(source: &Path, destination: &Path) -> Result<()> {
    let invalid = t(
        "올바른 v2 연결 파일인지 확인하세요.",
        "Check that the server file is a v2 connection file.",
    );
    ensure!(source.is_file() && !source.is_symlink(), invalid);
    let mut bytes = Vec::new();
    File::open(source)
        .context(invalid)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .context(invalid)?;
    ensure!(
        (64..=MAX_FILE as usize).contains(&bytes.len()) && bytes.starts_with(b"CAVEV2\x01\x00"),
        invalid
    );

    // Stage on the destination volume, including when Save As selects another drive.
    let save_error = t(
        "다른 파일 이름을 선택하거나 저장 폴더의 쓰기 권한을 확인하세요.",
        "Choose a new file name or check write access to the destination folder.",
    );
    let folder = destination.parent().context(save_error)?;
    let mut output = tempfile::NamedTempFile::new_in(folder).context(save_error)?;
    output.write_all(&bytes).context(save_error)?;
    output.as_file().sync_all().context(save_error)?;
    output.persist_noclobber(destination).context(save_error)?;
    Ok(())
}

pub fn download(host: &str, remote: &str, destination: &Path) -> Result<()> {
    ensure!(
        admin::destination(host) && admin::issue_path(remote),
        t(
            "발급 서버의 SSH 주소와 파일 절대 경로를 확인하세요.",
            "Check the issuing SSH host and the absolute path of the issued file.",
        )
    );
    ensure!(
        destination.is_absolute() && destination.file_name().is_some() && !destination.exists(),
        t(
            "이미 있는 파일을 덮어쓸 수 없습니다. 새 파일 이름을 선택하세요.",
            "Choose a new file name. Existing files cannot be overwritten.",
        )
    );
    let missing = t(
        "Windows OpenSSH 클라이언트 설치를 확인하세요.",
        "Check your Windows OpenSSH client installation.",
    );
    let temp_error = t(
        "사용자 폴더에 임시 파일을 만들 수 없습니다.",
        "Could not create a temporary file in your user folder.",
    );
    let user_dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context(temp_error)?;
    let staging = tempfile::tempdir_in(user_dir).context(temp_error)?;
    let file_name = "connection.caveconn";
    let status = ssh::openssh("scp.exe", host)?
        .creation_flags(CREATE_NO_WINDOW)
        .current_dir(staging.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-q", "--"])
        .arg(format!("{host}:{remote}"))
        .arg(file_name)
        .status()
        .context(missing)?;
    ensure!(
        status.success(),
        t(
            "서버에 발급한 파일이 있습니다. SSH 연결과 파일 읽기 권한을 확인하고 다운로드를 다시 시도하세요.",
            "Check SSH and read access to the issued file, then retry the download.",
        )
    );
    publish(&staging.path().join(file_name), destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn refuses_bad_envelopes_and_keeps_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("download");
        let target = dir.path().join("장치 파일.caveconn");
        let mut bytes = vec![0; MAX_FILE as usize + 1];
        bytes[..8].copy_from_slice(b"CAVEV2\x01\x00");
        for invalid in [&bytes[..63], &bytes[8..80], &bytes[..]] {
            fs::write(&source, invalid).unwrap();
            assert!(publish(&source, &target).is_err());
            assert!(!target.exists());
        }
        fs::write(&source, &bytes[..64]).unwrap();
        publish(&source, &target).unwrap();
        fs::write(&source, &bytes[..128]).unwrap();
        assert!(publish(&source, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), &bytes[..64]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
