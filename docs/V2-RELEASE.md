# Caveman v2 릴리스

## v2.0.0-alpha.5 설치 파일

[GitHub 프리릴리스](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/tag/v2.0.0-alpha.5)에서 사용 환경에 맞는 파일을 받으세요.

| 파일 | 용도 |
| --- | --- |
| `caveman-windows-x86_64.zip` | Windows x64 전체 휴대용 패키지. 제어창, 브리지, 대시보드, Linux 설치 도구와 서버 이미지를 포함합니다. |
| `caveman-windows-alpha4-patch.zip` | Alpha.4 전체 폴더의 사본에 적용하는 Windows 업데이트입니다. |
| `caveman-linux-x86_64.tar.gz` | Linux x86-64 관리 도구와 클라이언트를 수동 설치할 때 사용합니다. |
| `server.oci.tar` | Linux에서 서버 이미지만 별도로 불러올 때 사용합니다. |
| `SHA256SUMS` | 위 네 파일의 SHA-256입니다. |

Windows를 처음 설치할 때는 전체 ZIP을 빈 폴더에 풀고 `ControlRoom.exe`를 실행합니다. 기존 제어창이 열려 있다면 작업을 마친 후 먼저 닫으세요. ZIP에 포함된 Linux 압축 파일과 OCI 이미지는 따로 풀지 마세요. GitHub가 자동으로 만드는 Source code 압축 파일은 개발자용입니다. 이 시험판은 설치 마법사나 GHCR 이동 태그를 배포하지 않습니다.

### Alpha.4에서 업데이트

기존 제어창과 트레이 브리지를 종료하고, 기존 폴더의 사본에 패치를 풀어 덮어쓰세요. [Windows 업데이트 및 진단 안내](WINDOWS-BRIDGE-FIX.md)를 확인하세요. 기존에 연결한 Pod와 장치 등록은 유지됩니다.

Linux 설치 도구와 OCI 이미지는 Alpha.4의 배포 파일을 그대로 사용합니다. 이미지 태그는 `localhost/caveman-stack:v2.0.0-alpha.4`입니다.

### 이전 버전 사용자

제어창과 같은 폴더에 새 Linux 설치 도구를 두세요. 기존 계정에 접속한 뒤 **서버 관리**에서 누락된 서비스를 **시작**으로 복구하거나 **Pod 삭제…**에서 보관 후 삭제할 수 있습니다. 전용 이미지 정리 결과를 확인하세요. 다른 Pod 또는 컨테이너가 참조하는 이미지와 보관 데이터는 유지합니다.

### 여러 사람이 한 서버를 쓸 때

**일반 포트**를 비우면 18787부터, **관리 자동**을 누르면 18801부터 빈 번호를 고릅니다. 관리 포트를 비워 두면 관리 화면은 열리지 않습니다. **충돌 시 자동 변경**을 켜고 설치를 승인하면 입력한 번호가 사용 중일 때만 다른 번호를 선택합니다. 번호를 고정하려면 이 옵션을 끄세요.

기존 서비스가 쓰는 8080·8443을 비울 필요가 없습니다. 설치 후 **서버 관리 → 연결 검사**에서 실제 일반·관리 포트를 확인하세요. 공유 서버에서는 각 사용자가 자신의 SSH 계정으로 접속합니다.

### 무결성 확인

Windows PowerShell에서 아래 명령이 출력한 해시를 `SHA256SUMS`의 해당 줄과 대조하세요.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\caveman-windows-x86_64.zip
```

Linux에서 모두 내려받은 경우 다음 명령으로 확인합니다.

```sh
sha256sum -c SHA256SUMS
```

### 설치와 운영

- [Windows 제어창](V2-WINDOWS.md)에서 SSH 연결, Pod 설치, 방화벽 및 실제 Codex 요청 검사를 안내합니다.
- [원격 PC 관리](V2-PERSONAL.md)에서 개인 프로필로 WSL과 SSH 대상을 등록하는 방법을 확인하세요.
- Linux에서만 설치할 때는 빈 디렉터리에 `tar -xzf caveman-linux-x86_64.tar.gz`로 풀고 `bash scripts/v2/install-linux.sh --client --check`로 환경을 확인합니다. 서버는 [Linux 운영 안내](V2-LINUX.md)를 참고하세요.
- Pod를 수동으로 로드할 때는 `podman load -i server.oci.tar`를 실행하고 `localhost/caveman-stack:v2.0.0-alpha.4`을 선택합니다.
- 이번 시험판은 Windows 실행 파일에 별도 프로젝트 코드 서명을 적용하지 않았습니다. WebView2 구성 요소에는 Microsoft 배포본과 고지문이 포함됩니다.

### 개발자용 참고

`Cargo.lock`은 Rust 의존성을 고정합니다. Windows 대시보드를 새로 빌드할 때는 저장소 루트에서 `scripts/v2/build-dashboard.ps1`을 먼저 실행하세요. 제어창이 확인하는 Linux 유틸리티, 컨테이너 이미지 및 대시보드 해시는 해당 배포 파일과 일치해야 합니다. 패키지 교체 후에는 해시와 이미지 태그를 검증하고 제어창을 다시 빌드합니다.

이 태그의 검증된 사전 빌드 파일은 태그에 포함된 `release/v2.0.0-alpha.5/SHA256SUMS`로도 확인할 수 있습니다. 기존 운영 브랜치 및 정식 배포 채널과 구분하여 사용하세요.
