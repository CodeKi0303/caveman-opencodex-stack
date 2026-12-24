# CaveCodex Hub v2.0.0-alpha.12 · Pod 구성 요소 온라인 업데이트

## Alpha.11에서 패치 적용

[릴리스](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/tag/v2.0.0-alpha.12)에서 `caveman-windows-alpha11-patch.zip`을 받으세요. 처음 설치하거나 다른 버전을 사용하는 경우 `caveman-windows-x86_64.zip`을 새 폴더에 풀고 3단계부터 진행하세요.

1. 실행 중인 작업을 마친 뒤 Windows 제어창을 닫습니다. 기존 **Alpha.11 전체 폴더**를 복사합니다.
2. 패치 ZIP을 복사본에 풀고 같은 이름의 파일을 덮어씁니다. `CaveCodex Hub.exe`, `ControlRoom.exe`, `caveman-linux-x86_64.tar.gz`를 한 세트로 유지합니다. 기존 폴더에 있는 서버 이미지를 사용합니다.
3. 새 폴더 또는 복사본의 **CaveCodex Hub.exe**를 열고 **SSH로 내 서버 준비 → 접속 확인**에서 원래 Pod를 설치한 계정으로 연결합니다. 새 Pod를 만들 필요가 없습니다.

## 버전 확인과 적용

1. 실행 중인 Pod를 선택하고 **Pod 구성 및 업데이트 → 업데이트 확인**을 누릅니다. 서버에서 OpenCodex, Caveman CLI, Pod용 Codex CLI의 설치 버전과 npm 최신 안정판을 확인합니다. Bun은 새 OpenCodex가 요구하는 버전을 표시합니다.
2. **업데이트 및 복구 검토**에서 **서버 이미지 칸을 비워 두고** **백업 후 업데이트…**를 선택합니다. 대상을 확인하고 승인하면 서버가 다시 조회합니다. 필요한 경우 해당 SSH 계정의 관리 도구도 업데이트합니다.
3. 변경된 버전이 있으면 별도 이미지에서 설치와 검증을 진행합니다. 계정 및 공유 모델 설정을 대조하는 동안 연결이 잠시 끊깁니다. 완료될 때까지 SSH와 제어창을 유지하세요. 완료 후 **업데이트 확인**에서 결과를 확인합니다.

설치된 구성 요소가 모두 최신이면 이미지를 빌드하거나 Pod를 재시작하지 않습니다. 특정 이미지로 바꾸려면 **서버 이미지**에 신뢰할 수 있는 태그나 다이제스트를 직접 입력하세요. 최초 설치에는 동봉 이미지를 사용합니다. Windows·WSL 기기의 Codex, 호스트 CLI와 게이트웨이 자체는 패키지 업데이트 대상에서 제외됩니다.

## 서버 요구 사항과 복구

- 서버의 Podman에서 npm 레지스트리 및 패키지 파일에 접근할 수 있어야 합니다. Caveman 바이너리를 설치하는 경우 GitHub 릴리스 다운로드도 필요합니다. 선택한 Pod의 프록시 설정과 추가 CA를 사용합니다.
- 현재 이미지의 Node.js와 npm으로 버전을 조회합니다. 호스트에 Node.js를 설치하거나 프로젝트 소스를 복사할 필요가 없습니다. 현재 설치된 이미지, 새 이미지, 상태 복사본과 백업을 보관할 디스크 공간을 확보하세요.
- npm의 `latest`가 정식 버전이 아니거나 현재보다 낮으면 중단합니다. 버전 조회와 이미지 빌드에 실패하면 기존 서비스를 유지합니다. 배포 후 연결 확인에 실패하면 기존 복구 절차를 실행합니다.
- 계정과 모델 연결을 유지하며 되돌리려면 **이전 이미지로 전환…**을 사용합니다. **전체 복원**은 데이터도 백업 시점으로 돌아갑니다. [복구 범위](KEEP-CONNECTIONS.ko.md)

## Linux 명령

Alpha.12 관리 도구로 아래 명령을 실행할 수 있습니다. `lab`은 실제 Pod 이름으로 바꿉니다.

```bash
cavectl update lab --check --json
cavectl update lab --latest
```

제어창에서 승인하거나 명령을 실행할 때 한 번 확인합니다. 백그라운드 예약을 자동 등록하지 않습니다. 정기 실행이 필요하면 기존 서버의 유지보수 작업에서 Pod 소유자 계정으로 두 번째 명령을 실행하세요. `--fingerprint`에 `cavectl list --json`의 해당 Pod 지문을 지정하면 이름만 같은 다른 Pod로 바뀌었을 때 중단합니다.

## 소스에서 패치 빌드

Linux x86-64에서 `musl` 도구와 해당 Rust 타깃을 준비합니다. Alpha.11의 [Linux 도구 원본](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.11/caveman-linux-x86_64.tar.gz)을 저장소 루트에 `base.tar.gz`로 저장합니다. 패키징은 Python 3.11 이상에서 실행합니다.

```bash
cargo build --locked --release --target x86_64-unknown-linux-musl -p cavectl
python3 scripts/v2/package-hub-linux.py --base base.tar.gz \
  --control target/x86_64-unknown-linux-musl/release/cavectl \
  --output caveman-linux-x86_64.tar.gz --pin
```

위 명령이 새 관리 도구와 압축 파일의 SHA-256을 `crates/windows/src/bootstrap.rs`에 기록합니다. 변경한 소스와 생성한 압축 파일을 함께 Windows x64 빌드 환경으로 옮깁니다. Windows SDK와 Rust MSVC 도구를 사용하고 소스의 LF 줄바꿈을 유지합니다. 배포할 때는 개인 경로가 남지 않도록 Rust의 `--remap-path-prefix` 옵션을 설정하세요.

```powershell
cargo build --locked --release -p caveman-windows --bins
python scripts/v2/package-hub.py --pod-patch --bin target/release --linux caveman-linux-x86_64.tar.gz --output .
```

배포 전에 별도의 시험용 Pod에서 버전 확인, 변경 없는 재실행, 백업 후 업데이트, 이전 이미지로 전환을 점검하세요. 패치에 Windows 코드 서명은 포함되지 않습니다.
