# CaveCodex Hub

**v2.0.0-alpha.15 프리릴리스 · 기기별 모델 진단과 강제 동기화**

**모델 및 동기화 → 내 기기별 반영 상태**에서 이 PC의 충돌 원인을 확인하세요. **강제 동기화…**는 선택한 기기의 설정을 백업한 뒤 Pod의 기본 모델과 Hub 관리 항목을 다시 적용합니다. [기기별 사용법](docs/CAVECODEX-HUB.ko.md#기기별-모델-동기화)

Hub 업데이트 후 외부 기기가 보이지 않으면 기존 Pod의 Windows 연결을 선택하고 **기기 추가 → 설치 및 연결…**에서 같은 SSH 계정이나 WSL 배포판을 지정하세요. 기존 Pod는 다시 설치할 필요가 없습니다. [Alpha.15 적용 안내](docs/V2-RELEASE.md)

기기 등록과 Codex CLI 설치 결과가 분리됩니다. CLI가 이미 있거나 설치되지 않은 환경에서도 연결 설정을 적용할 수 있습니다. 제어창의 스크롤 후 버튼 글자가 깨지는 문제도 수정했습니다.

**Pod 구성 및 업데이트 → 업데이트 확인**에서 실행 중인 Pod의 버전과 npm 최신 안정 버전을 비교합니다.
**업데이트 및 복구 검토**에서 서버 이미지 칸을 비우고 **백업 후 업데이트…**를 선택하면
OpenCodex, Caveman, Pod용 Codex CLI와 필요한 Bun을 자동으로 갱신합니다. 변경이 없으면 서버를 재시작하지 않습니다.
[설치와 업데이트 방법](docs/POD-UPDATES.ko.md)

Alpha.14 사용자는 제어창과 트레이 브리지를 종료하고 전체 폴더를 복사한 뒤 복사본에 패치를 덮어쓰세요. 처음 설치하거나 다른 버전을 사용하는 경우 전체 ZIP을 새 폴더에 풉니다.

**조직의 공개 CA가 필요할 때** 기존 Pod의 **연결 검사 → 프록시 및 CA → CA 인증서 첨부…**에서 파일을 선택하세요. 임시 검사 후 해당 Pod에만 적용할 수 있습니다. [인증서 적용과 제거](docs/CAVECODEX-HUB.ko.md)

**Pod에서 HTTPS 연결이 끊길 때** 일반 Linux 계정으로 **내 서버 선택 → 연결 검사 → 프록시 및 CA → 검사 후 적용…**을 선택하세요. 임시 검사가 성공해야 해당 Pod에 프록시를 저장합니다. [기존 Pod에서 사용하기](docs/CAVECODEX-HUB.ko.md)

[기기 연결과 Linux 사용자 그룹 복구](docs/CAVECODEX-HUB.ko.md) · **CaveCodex Hub.exe**를 실행하세요. 메인 제어창은 Rust와 Windows 기본 컨트롤을 사용합니다. OpenCodex 원본 대시보드를 열 때만 별도의 WebView2 프로그램을 실행합니다. 기존 프로필과 서비스 경로를 유지합니다.

[빠른 연결과 기기별 Codex CLI 로그인·업데이트](docs/QUICK-SETUP.ko.md) · 전체 ZIP을 새 폴더에 풀고 **CaveCodex Hub.exe**를 연다. **SSH로 내 서버 준비 → 접속 확인 → 설치하고 이 PC 연결**을 선택한다. 서버가 있으면 **이 PC 연결**을 선택한다. Windows·WSL·Linux x64의 첫 Codex CLI 설치는 동봉한 0.177.4를 사용하며 Node.js나 npm이 필요 없다.

[Windows 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/caveman-windows-x86_64.zip) · [Alpha.14용 패치](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/caveman-windows-alpha14-patch.zip) · [릴리스와 체크섬](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/tag/v2.0.0-alpha.15) · [적용 범위](docs/V2-RELEASE.md#적용-범위)

[처음 설치, 개인 Pod 로그인, 공유 모델 연결과 동기화](docs/PERSONAL.md)

**내 기기**에서 이 PC와 원격 PC를 연결한다. **기기 설정**에서 해당 기기의 CLI를 업데이트한다. 원본 OpenCodex가 공급자, 계정, 라우팅과 모델별 설정을 관리한다.

## 기존 OpenAI 호환 모델 서버 연결

각자 **Pod 구성·업데이트 → 공유 로컬 모델 연결**에서 같은 API 주소와 본인의 키를 등록한다. Windows나 Linux에 있는 서비스도 개인 Pod에서 접근할 수 있으면 된다. 각 사용자에게 모델 서버 사본을 설치하거나 사용자별 Pod를 같은 네트워크에 모을 필요가 없다.

**모델 및 동기화 → 기본 모델 및 동기화**에서 사용할 모델을 고른다. Codex의 내장 공급자는 openai를 유지한다. 공유 모델은 연결 결과의 전체 ID로 선택한다. 기존 caveman-local/모델ID도 그대로 사용할 수 있다.

## 호환성

Alpha.5 설치본에서 넘어올 때는 이전 폴더를 남겨 두고 새 제어창, 브리지와 Linux 도구를 함께 사용한다. 새 동기화 기능은 새 Pod 이미지와 클라이언트에서 제공한다. 개인 Pod의 기존 인증 방식과 주소는 자동으로 변경하지 않는다. 이전 버전의 단계별 문서에서는 메뉴 이름이 다를 수 있다.

[Windows](docs/V2-WINDOWS.md) · [Linux](docs/V2-LINUX.md) · [설계](docs/V2-DESIGN.md) · [이전](docs/V2-MIGRATION.md)

## 기존 Pod 이미지 교체

**Pod 구성 및 업데이트 → 업데이트 확인 → 업데이트 및 복구 검토**에서 현재 로컬 모델과 계정 설정을 유지하며 이미지를 교체할 수 있습니다. 이전 이미지로 전환해도 이후 추가한 모델 연결은 유지됩니다. 데이터까지 되돌릴 때만 **전체 복원**을 사용하세요. [연결 유지와 복구 방법](docs/KEEP-CONNECTIONS.ko.md)

빠른 연결은 필요한 경우 지원되는 Linux UFW 규칙을 함께 설정합니다. **내 서버 선택 → 서버 유지보수 → 연결 검사**에서 이 PC의 접속과 해당 Pod의 외부 통신을 확인할 수 있습니다. [자동 갱신과 해제 방법](docs/POD-CONNECTIVITY.ko.md)

## 이전 버전에서 중지된 Pod

새 ZIP의 제어창으로 처음 설치한 SSH 계정에 연결하고 **내 Pod**에서 기존 Pod를 선택하세요. 시작에 실패한 Pod도 새로 만들 필요가 없습니다.

- **시작**을 선택하면 설치 기록을 확인하고 필요 시 해당 계정의 관리 도구를 갱신합니다. 서비스 생성에 실패한 경우 기존 주소, 인증서, 장치와 데이터를 유지한 채 서비스 등록을 복구합니다.
- **Pod 삭제…**에서 이름을 확인하고 **보관 후 Pod 삭제**를 누르면 등록이 해제됩니다. 전용 번들 이미지를 정리할 수 있습니다. 다른 Pod나 별도 컨테이너가 참조하는 이미지는 유지됩니다.
- VS Code에서 이미지의 Run을 누르면 기존 서비스와 별개의 컨테이너가 생길 수 있습니다. 등록된 Pod는 제어창에서 시작하세요.

## 여러 사람이 한 서버를 쓸 때

새 Pod는 일반 포트를 18787부터, 웹 포트를 18801부터 자동 배정합니다. **개인 서버 만들기 → 고급 설정**에서 웹을 끄거나 특정 번호를 지정할 수 있습니다. 고정 번호가 필요하면 **포트가 사용 중이면 다른 번호 선택**을 끄세요.

기존 서비스가 쓰는 8080·8443을 비울 필요가 없습니다. 설치 후 **내 Pod → 연결 검사**에서 실제 일반·웹 포트를 확인하세요. 공유 서버에서는 각 사용자가 자신의 SSH 계정으로 접속합니다.

## Windows ZIP에서 시작하기

압축을 새 폴더에 풀고 동봉한 **START-HERE.ko.md**를 확인한다. 이전 제어창의 작업을 마치고 그 창만 닫은 뒤 시험판을 연다. 실행 중인 브리지는 그대로 둘 수 있다.

- **연결 파일이 있다면** 연결 파일로 시작에서 내 기기의 파일을 고르고 이 PC에 연결한다.
- **처음 준비한다면** SSH로 내 서버 준비 → 접속 확인 → 설치하고 이 PC 연결을 선택한다. 기본 이름과 빈 포트를 자동으로 고른다. 필요한 경우 고급 설정에서 변경한다.
- **기존 서버가 있다면** 설치할 때 쓴 SSH 계정으로 접속한다. 내 Pod에서 기존 인스턴스를 선택하고 Pod 구성·업데이트를 연다. 로그인, 공유 모델 연결과 버전 확인을 여기서 진행할 수 있다.
- **WSL 또는 다른 Linux PC**는 기기 추가에서 선택한다. 기기별로 CLI 로그인, 앱 연결과 압축을 관리하고 기기 설정에서 CLI를 업데이트한다.

## 먼저 확인할 사항

- Linux 서버는 SSH 로그인 계정의 Podman과 systemd를 사용합니다. 일반 계정은 rootless Podman과 사용자 서비스를, root는 root 소유 Podman과 시스템 서비스를 사용합니다. Ubuntu 24.04·26.04, Debian 13의 x86-64 환경을 목표로 합니다. 인스턴스마다 별도 포트와 상태 디렉터리를 사용합니다.
- Windows에서는 기기용 Codex CLI가 없으면 설치합니다. 제어창을 닫아도 트레이 브리지는 연결을 유지합니다. 모델 요청은 LAN HTTPS로 전송합니다. SSH는 서버 설치 및 원격 기기 설정에 사용합니다.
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

다음 예시에서 주소는 서버의 실제 사설 IPv4로 바꾸세요. 최초 시험은 다른 서비스와 겹치지 않는 이름을 사용하세요. 웹 화면이 필요 없으면 `--admin-port`를 생략합니다.

```bash
cavectl install lab --bind 192.168.1.20 --admin-port auto --image localhost/caveman-stack:v2-test --dry-run
cavectl install lab --bind 192.168.1.20 --admin-port auto --image localhost/caveman-stack:v2-test
cavectl status lab
cavectl login lab
```

Windows에서는 [제어창의 Codex OAuth 로그인](docs/CODEX-POOL-OAUTH.ko.md)으로 풀에 계정을 추가하거나 Pod 기본 계정에 로그인할 수 있습니다. 제어창이 브라우저의 승인 결과를 자동으로 전달합니다.

위의 CLI 명령으로 직접 기본 계정에 로그인할 때는 원격 브라우저에서 OAuth 인증을 마친 뒤 두 번째 SSH 창에서 `cavectl login-callback lab`을 실행해 콜백 URL을 표준 입력으로 전달합니다. 콜백과 암호는 메시지나 명령줄 인자에 남기지 마세요.

```bash
cavectl login-status lab
caveman-client issue lab laptop --out "$HOME/laptop.caveconn"
```

연결 파일을 안전하게 전달하고 암호는 별도로 공유합니다. Windows에서 **Control Room → 이 PC → 파일 선택… → 이 PC 연결** 순으로 진행하세요. 실행 중인 앱의 재시작은 사용자가 선택합니다. 관리 권한이 필요한 기기에만 발급 명령에 `--admin`을 추가합니다.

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
