# Caveman OpenCodex Stack

**[OpenCodex 대시보드와 사용자별 원격 PC 연결 안내](docs/V2-PERSONAL.md)** · [Windows 제어창](docs/V2-WINDOWS.md) · [Linux](docs/V2-LINUX.md)

개인용 Linux 서버 한 대에 사용자별 AI 게이트웨이를 설치하고 Windows에서 연결을 관리합니다. 이 버전은 **v2.0.0-alpha.5 시험판**입니다. 기존 v1 서비스와 별도 이름·포트·저장소를 사용하세요.

설치 직후 **연결 검사 → Pod 외부 통신 설정**에서 DNS와 HTTPS를 확인하고, **실제 Codex 요청…**에서 승인하면 실제 모델의 응답까지 확인할 수 있습니다. 등록된 기기는 **내 연결**에서도 실요청을 시험할 수 있습니다.

## Windows 로컬 브리지 업데이트

Alpha.4를 쓰고 있다면 [Windows 업데이트 패치](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.5/caveman-windows-alpha4-patch.zip)를 기존 Alpha.4 폴더의 사본에 적용하세요. 새로 설치하거나 더 이전 버전을 쓰고 있다면 [Windows 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.5/caveman-windows-x86_64.zip)을 빈 폴더에 푸세요. 실행 전 기존 제어창을 닫고 트레이에서 **브리지 종료**를 선택하세요.

기존 Pod와 장치 등록은 그대로 사용할 수 있습니다. **내 연결**이 정상이라면 설정을 복원할 필요가 없습니다. 처음 **Codex만 연결**을 적용할 때 로컬 포트가 이미 사용 중이거나 Windows에서 열 수 없으면 다른 포트를 찾습니다. [업데이트 및 진단 안내](docs/WINDOWS-BRIDGE-FIX.md)를 확인하세요.

## 이전 버전에서 중지된 Pod

새 ZIP의 제어창으로 처음 설치한 SSH 계정에 연결하고 **서버 관리**에서 기존 Pod를 선택하세요. 시작에 실패한 Pod도 새로 만들 필요가 없습니다.

- **시작**을 선택하면 설치 기록을 확인하고 필요 시 해당 계정의 관리 도구를 갱신합니다. 서비스 생성에 실패한 경우 기존 주소, 인증서, 장치와 데이터를 유지한 채 서비스 등록을 복구합니다.
- **Pod 삭제…**에서 이름을 확인하고 **보관 후 Pod 삭제**를 누르면 등록이 해제됩니다. 전용 번들 이미지를 정리할 수 있습니다. 다른 Pod나 별도 컨테이너가 참조하는 이미지는 유지됩니다.
- VS Code에서 이미지의 Run을 누르면 기존 서비스와 별개의 컨테이너가 생길 수 있습니다. 등록된 Pod는 제어창에서 시작하세요.

## 여러 사람이 한 서버를 쓸 때

**일반 포트**를 비우면 18787부터, **관리 자동**을 누르면 18801부터 빈 번호를 고릅니다. 관리 포트를 비워 두면 관리 화면은 열리지 않습니다. **충돌 시 자동 변경**을 켜고 설치를 승인하면 입력한 번호가 사용 중일 때만 다른 번호를 선택합니다. 번호를 고정하려면 이 옵션을 끄세요.

기존 서비스가 쓰는 8080·8443을 비울 필요가 없습니다. 설치 후 **서버 관리 → 연결 검사**에서 실제 일반·관리 포트를 확인하세요. 공유 서버에서는 각 사용자가 자신의 SSH 계정으로 접속합니다.

## Windows ZIP에서 시작하기

[Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.5/caveman-windows-x86_64.zip) · [모든 다운로드와 체크섬](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/tag/v2.0.0-alpha.5)

ZIP 전체를 한 폴더에 풀고 `ControlRoom.exe`를 여세요. 이전 버전의 제어창이 열려 있으면 먼저 닫으세요.

- **연결 파일이 있다면** 내 연결 → 파일 선택… → 파일 암호 → 이 PC 연결 순으로 진행하세요. 연결 시 감지된 앱의 설정이 변경됩니다.
- **처음 서버를 준비한다면** Windows OpenSSH에서 호스트 키를 확인해 등록하세요. **서버 준비 시작**에서 `Host` 별칭이나 `user@host`를 입력하고 **SSH 연결 확인**을 누르세요. 키 인증을 먼저 시도하고 암호가 필요할 때만 입력창을 엽니다. **Linux 관리 도구**가 표시되면 대상과 변경할 내용을 확인한 뒤 **관리 도구 설치**를 승인하세요. 이 단계까지는 서버 인스턴스(Pod)가 생기지 않습니다.
- **첫 서버 만들기**가 열리면 이 계정의 Pod가 0개입니다. 이름(예시 `lab`)을 입력하고 서버의 사설 LAN IP를 확인하세요. OpenCodex 관리 화면이 필요하면 **관리 자동**을 누르세요. 서버 이미지 칸은 비워 두어도 됩니다. **Pod 설치 및 시작**을 누르고 확인하면 서버를 만듭니다. root로 접속했다면 root 소유의 시스템 서비스가 등록됩니다.
- **기존 서버를 관리한다면** Pod 소유자의 계정으로 SSH에 접속하세요. **서버 관리**에 그 계정의 Pod 이름, 상태, 주소가 자동으로 표시됩니다. `cave-v2` 소유의 Pod는 `cave-v2`로 접속해야 보입니다. 조회에 실패하면 **목록 다시 확인**을 누르세요.

장치 발급 시 **관리 권한 포함**은 선택한 서버에 관리 포트가 있는 경우에만 사용할 수 있습니다. 파일 암호는 선택 사항입니다. 암호를 비우면 파일만으로 장치에 부여된 권한을 사용할 수 있으므로 보관과 전달에 주의하세요.

Windows 시험 ZIP에는 Linux 설치 파일과 서버 이미지가 들어 있습니다. `caveman-linux-x86_64.tar.gz`와 `server.oci.tar`는 압축을 풀지 않고 실행 파일 옆에 두세요. [Windows 사용 안내와 문제 해결](docs/V2-WINDOWS.md)에서 설치 조건과 장치 발급 방법을 확인할 수 있습니다.

```text
Windows Codex Desktop / CLI ─┐
Claude Desktop / CLI ────────┴─ Bridge.exe (127.0.0.1)
                                   │ HTTPS · 기기별 키
Linux / WSL → 로컬 브리지 ─────────┤
                                   ▼
                         Rust LAN 게이트웨이
                           ├─ Responses → Caveman → OpenCodex → 선택한 제공자·모델
                           ├─ 모델 목록·이미지·Claude → OpenCodex
                           └─ 원문 복구 MCP → 해당 인스턴스의 CCR 저장소

ControlRoom.exe ── SSH ── cavectl ── systemd ── Podman
브라우저 ── 선택한 HTTPS 관리 포트 ── OpenCodex 관리 화면
```

Caveman은 압축 가능한 도구 결과 등을 줄여 OpenCodex에 전달합니다. OpenCodex는 설정된 계정과 모델 제공자를 선택합니다. 압축 여부는 입력 형식과 크기에 따라 달라집니다. 원문 복구 핸들이 있으면 같은 인스턴스의 MCP가 원문을 조회합니다. 모든 요청에서 토큰이 줄어드는 것은 아닙니다.

## 먼저 확인할 사항

- Linux 서버는 SSH 로그인 계정의 Podman과 systemd를 사용합니다. 일반 계정은 rootless Podman과 사용자 서비스를, root는 root 소유 Podman과 시스템 서비스를 사용합니다. Ubuntu 24.04·26.04, Debian 13의 x86-64 환경을 목표로 합니다. 인스턴스마다 별도 포트와 상태 디렉터리를 사용합니다.
- Windows는 설치된 Codex와 Claude의 연결을 관리합니다. 제어창을 닫으면 트레이 브리지만 남습니다. 일반 모델 요청은 LAN HTTPS로 전송합니다. SSH는 서버 관리에만 사용합니다.
- 기본 모드는 OpenCodex 계정 풀을 사용합니다. 브리지는 클라이언트의 계정 인증 헤더를 제거합니다. 앱 인증 전달은 서버와 클라이언트가 모두 명시적으로 허용할 때만 사용하세요.
- Windows 설치 파일은 현재 서명되지 않은 시험 빌드입니다. 운영 전환 전에 [이전 및 검증 절차](docs/V2-MIGRATION.md)를 확인하세요.

## 소스에서 시작하기

아래 명령은 v2 소스가 있는 체크아웃에서 실행합니다. 정식 이미지가 게시되기 전에는 로컬 빌드 이름을 지정합니다. 현재 안정판 Rust, C 컴파일러, Linux Podman, slirp4netns가 필요합니다. Node와 Bun은 서버 이미지 안에 설치됩니다. 예시는 일반 사용자용입니다. root로 직접 로그인해 root 소유 서버를 설치할 때는 `--enable-linger`를 생략하세요.

```bash
bash scripts/v2/install-linux.sh --server --check
bash scripts/v2/install-linux.sh --server --enable-linger
export PATH="$HOME/.local/bin:$PATH"
scripts/v2/build-server.sh localhost/caveman-stack:v2-test
cavectl doctor
```

다음 예시에서 주소는 서버의 실제 사설 IPv4로 바꾸세요. 최초 시험은 다른 서비스와 겹치지 않는 이름을 사용하세요. 관리 화면이 필요 없으면 `--admin-port`를 생략합니다.

```bash
cavectl install lab --bind 192.168.1.20 --admin-port auto --image localhost/caveman-stack:v2-test --dry-run
cavectl install lab --bind 192.168.1.20 --admin-port auto --image localhost/caveman-stack:v2-test
cavectl status lab
cavectl login lab
```

원격 브라우저에서 OAuth 인증을 마치면 두 번째 SSH 창에서 `cavectl login-callback lab`을 실행해 콜백 URL을 표준 입력으로 전달합니다. 콜백과 암호는 메시지나 명령줄 인자에 남기지 마세요.

```bash
cavectl login-status lab
caveman-client issue lab laptop --out "$HOME/laptop.caveconn"
```

연결 파일을 안전하게 전달하고 암호는 별도로 공유합니다. Windows에서 **Control Room → 내 연결 → 파일 선택… → 이 PC 연결** 순으로 진행하세요. 실행 중인 앱의 재시작은 사용자가 선택합니다. 관리 권한이 필요한 기기에만 발급 명령에 `--admin`을 추가합니다.

## 운영 안내

| 작업 | 안내 |
| --- | --- |
| 사용자별 설치, OAuth, 업데이트와 롤백, 추가 CA·프록시·로컬 모델 | [Linux 운영](docs/V2-LINUX.md) |
| 브리지, 트레이, WSL·SSH 작업, 설정 복구 | [Windows 사용법](docs/V2-WINDOWS.md) |
| 인증, 압축 대상, SSE, 경로별 예외, 집계 | [전송 경로](docs/V2-TRANSPORT.md) |
| 구현 범위, 실패 처리와 검증 결과 | [설계와 검증](docs/V2-DESIGN.md) |
| 기존 서버를 유지한 병행 시험과 복귀 | [이전 절차](docs/V2-MIGRATION.md) |
| 릴리스 파일과 무결성 검증 | [릴리스](docs/V2-RELEASE.md) |

## 개발자 검증

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
python3 tests/v2/client_e2e.py
scripts/v2/build-server.sh localhost/caveman-stack:v2-test
python3 tests/v2/smoke.py localhost/caveman-stack:v2-test
```

격리 시험은 임시 홈, 일회용 인증서와 기기 키, 임의의 루프백 포트를 사용합니다. 실제 모델 계정이 필요하지 않습니다. 서버 패키지는 [npm 잠금 파일](packaging/server/package-lock.json)과 [Cargo.lock](Cargo.lock)으로 고정합니다. 소스와 패키지를 배포할 때 [프로젝트 라이선스](LICENSE)와 [외부 구성 요소 고지](THIRD_PARTY.md)를 함께 확인하세요.
