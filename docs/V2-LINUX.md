# Linux에서 Caveman v2 설치와 운영

[Alpha.15 시작 안내](PERSONAL.md) · [공유 모델과 기기별 동기화](PERSONAL.md#여러-로컬-모델-연결하기)

대상 환경은 Ubuntu 24.04·26.04 LTS와 Debian 13의 x86_64입니다. 각 배포판의 실제 로그인 세션과 재부팅 검증은 진행 중입니다. 서버에는 Podman과 Quadlet이 필요합니다. SSH 로그인 계정이 자신이 설치한 Pod를 소유합니다. 일반 사용자는 rootless Podman과 사용자 systemd를, root는 root 소유 Podman과 시스템 systemd를 사용합니다. 기존 Pod를 관리하려면 원래 설치한 계정으로 직접 SSH에 접속하세요. 모델 요청은 클라이언트의 로컬 브리지에서 서버의 LAN 주소로 HTTPS를 통해 직접 전송됩니다. 관리용 웹 서버나 SSH 터널은 필요하지 않습니다.

## 수동 설치 기기의 모델 동기화

Alpha.15 클라이언트를 설치한 사용자 계정에서 기존 연결과 같은 환경으로 실행하세요. `caveman-client sync-settings --check`는 적용 상태와 원인을 조회하며 설정과 목록을 변경하거나 서버에 결과를 전송하지 않습니다. 일반 반영은 `caveman-client sync-settings`를 사용하세요.

이 기기의 직접 수정 내용을 덮어쓸 때만 `caveman-client sync-settings --force --confirm`을 실행합니다. 변경 전의 설정과 관리 기록은 클라이언트 저장소의 `sync-backups`에 저장합니다. 기본 경로는 `~/.config/caveman-client/sync-backups`이며 `CAVEMAN_CLIENT_HOME`을 설정했다면 해당 디렉터리 아래에 저장합니다. 백업에는 인증 정보가 포함될 수 있습니다. 결과의 `state`가 `applied`인지 확인한 뒤 새 Codex 세션을 시작하세요.

## 설치 파일 준비

검증한 Linux 릴리스의 압축을 풀거나 저장소를 복제합니다. 아래 예시는 저장소 루트에서 실행합니다. 릴리스에 설치 스크립트와 실행 파일이 같은 디렉터리에 있으면 `scripts/v2/install-linux.sh` 대신 `./install-linux.sh`를 사용합니다. 릴리스 바이너리를 사용하면 호스트에 Rust, Node.js, Bun을 설치할 필요가 없습니다. Git 소스에서 빌드하려면 현재 안정판 Rust와 Cargo가 필요합니다. 설치기는 잠금 파일을 사용해 선택한 패키지를 빌드합니다.

아래는 일반 계정에서 사용자 서비스를 설치하는 예입니다. root 소유 Pod를 설치하려면 root로 직접 SSH에 로그인해 `--server --check`로 환경을 확인한 뒤 `--server`로 설치합니다. root 서비스에는 `--enable-linger`가 필요하지 않습니다.

```bash
bash scripts/v2/install-linux.sh --server --check
bash scripts/v2/install-linux.sh --server --enable-linger
export PATH="$HOME/.local/bin:$PATH"
cavectl doctor
```

- `--check`는 환경을 검사합니다. 일반 계정은 필요한 시스템 패키지 설치에 sudo 권한을 사용합니다. root는 호스트 패키지를 직접 설치하므로 진행 전에 대상 서버와 설치 목록을 확인하세요. Windows 제어창에서는 **서버 준비 시작 → SSH 연결 확인**에서 접속하고, 필요할 때 **Linux 설치 도구 → 설치 도구 설치**를 승인합니다. 도구가 준비되면 SSH 로그인 계정의 Pod를 자동 조회합니다. 첫 인스턴스는 **첫 서버 만들기 → Pod 설치 및 시작**에서 별도로 만듭니다. 기존 인스턴스는 **서버 관리**에서 선택합니다.
- 기존 배포본이 설치한 발급 도구만 바꾸려면 새 Linux 배포본에서 `scripts/v2/install-linux.sh --server --issuer-only`를 실행합니다. `--check`를 추가하면 교체 없이 검증합니다. 기존 설치 기록이 일치해야 하며, 대상은 현재 로그인 계정의 `caveman-client`와 해당 설치 기록뿐입니다. Pod와 브리지를 재시작하지 않습니다.
- `--enable-linger`는 일반 사용자가 로그아웃한 뒤에도 사용자 서비스가 실행되도록 요청합니다. 시스템 정책상 허용되지 않으면 호스트 관리자가 해당 계정에 대해 활성화해야 합니다. 같은 사용자에게 `/etc/subuid`와 `/etc/subgid`에 각각 겹치지 않는 65,536개 이상의 범위가 필요합니다.
- `--server`는 `cavectl`과 연결 파일 발급용 `caveman-client`를 설치합니다. `--client`는 클라이언트만 설치합니다. 한 계정에서 두 역할을 사용하려면 `--both`를 선택합니다. 기존 설치를 갱신할 때 같은 명령을 다시 실행합니다. 관리 기록이 없거나 사용자가 수정한 다른 파일은 덮어쓰지 않습니다.
- WSL에서도 동일한 배포판과 명령을 사용합니다. 서버를 실행하려면 systemd가 필요하며, 일반 사용자 서비스와 자동 시작 브리지는 사용자 세션도 사용합니다. 수동 브리지만 사용할 때는 systemd가 없어도 됩니다. WSL 인스턴스 자체가 종료되면 사용자 서비스도 종료됩니다.

## 서버 인스턴스 만들기

아래 설치 예시는 저장소 루트에서 `scripts/v2/build-server.sh localhost/caveman-stack:v2-test`로 만든 로컬 이미지를 사용합니다. 정식 stable 이미지가 게시된 이후에는 `--image`를 생략할 수 있습니다. 예시 IP를 서버에 실제로 할당된 사설 IPv4 주소로 바꾸세요. 같은 컴퓨터에서만 사용할 때는 `127.0.0.1`을 사용합니다. 공인 IP와 전체 인터페이스 바인딩은 거부합니다.

```bash
cavectl install lab --bind 192.168.1.20 --image localhost/caveman-stack:v2-test --dry-run
cavectl install lab --bind 192.168.1.20 --image localhost/caveman-stack:v2-test
cavectl list --json
cavectl status lab
```

`cavectl list`는 실행한 계정 소유의 Pod만 표시합니다. `cave-v2`가 설치한 Pod는 `cave-v2`로 직접 SSH 접속해 조회하세요. root 접속으로 다른 계정의 Pod나 상태를 자동 이전하지 않습니다. root의 `cavectl install`은 시스템 Quadlet을 등록하고 시스템 서비스를 시작합니다. `--dry-run`에서 Pod 이름, LAN 주소와 포트를 먼저 확인하세요.

한 계정에 인스턴스를 최대 5개까지 생성합니다. 이름은 소문자로 시작하는 영문 소문자·숫자·하이픈 조합으로 31자 이내이며 하이픈으로 끝날 수 없습니다. 일반 포트는 18787부터 같은 계정의 중지된 인스턴스가 사용하는 포트를 제외하고, 실제로 바인딩할 수 있는 번호를 고릅니다. `--port 18800`으로 직접 지정할 수 있습니다. 방화벽은 신뢰하는 LAN 기기에서 해당 포트로만 접근을 허용하세요. 설치기는 공유기나 방화벽을 변경하지 않습니다.

자동 관리 포트는 18801부터 찾습니다. 일반·관리 포트의 자동 선택 범위는 각각 1,000개입니다. 아래 명령은 8080·8443을 선호하되 이미 점유된 경우 다른 번호를 고릅니다. CLI에서 직접 지정한 번호는 기본적으로 고정됩니다. `--allow-port-fallback`을 추가할 때만 다른 번호를 허용합니다.

```bash
cavectl install lab --bind 192.168.1.20 --port 8080 --admin-port 8443 --allow-port-fallback --image localhost/caveman-stack:v2.0.0-alpha.6 --dry-run
```

`--dry-run`의 결과는 예상값입니다. 실행 시 서버 상태를 다시 검사합니다. Linux 네트워크 네임스페이스에 임시로 포트를 예약해 다른 로그인 계정의 동시 설치와 충돌을 방지합니다. 같은 계정의 다른 설치는 최대 120초 동안 먼저 진행 중인 작업을 기다립니다. 다른 계정의 중지된 서비스에 대한 예약은 조회하지 않습니다. 이미 발급된 장치의 주소를 보존하기 위해 기존 Pod를 시작할 때는 포트를 자동 변경하지 않습니다.

이전 패키지의 관리 도구만 갱신하려면 새 Linux 배포본을 풀고 설치한 계정에서 `bash scripts/v2/install-linux.sh --server --control-only`를 사용합니다. 설치 기록과 기존 바이너리가 일치해야 하며, 발급기와 실행 중인 Pod는 유지됩니다.

기본 인증은 서버의 OpenCodex 계정 풀을 사용합니다. `forward` 연결 파일을 CLI로 가져오려면 `caveman-client import 파일경로 --allow-forward`로 앱 인증 전달에 명시적으로 동의해야 합니다. 클라이언트의 인증을 전달할 때는 설치 시 `--auth forward`를 지정합니다. OpenCodex 관리 화면이 필요할 때만 별도 HTTPS 포트 `--admin-port auto` 또는 고정 번호를 지정하는 `--admin-port 18801`을 추가합니다. 이 포트는 같은 LAN 주소에 공개됩니다. 관리자용 연결 파일은 별도로 발급합니다.

TLS 인증서는 지정한 IP에 대해 365일 유효한 자체 서명 인증서로 만듭니다. 조직에서 발급한 PEM 인증서와 암호가 없는 개인 키가 있으면 설치 명령에 `--cert /path/server.crt --key /path/server.key`를 함께 추가합니다. 인증서의 IP SAN과 서버 키가 일치해야 합니다. 인증서 교체는 자동화되지 않으므로 만료 전 갱신과 연결 파일 재발급을 계획하세요.

기본 이미지는 `ghcr.io/codeki0303/caveman-opencodex-stack:stable`입니다. 레지스트리에 해당 이미지가 게시되기 전에는 직접 검증한 이미지의 `--image registry.example.org/team/caveman:버전` 또는 `--image localhost/caveman:test`를 지정합니다. `localhost/`는 미리 빌드한 로컬 이미지로 처리합니다. 원격 이미지는 태그 또는 `@sha256:...` 다이제스트로 지정하고 실제로 실행할 때는 이미지 ID로 고정합니다.

## Pod 로그인과 기기 발급

개인 Pod는 제어창의 **Pod 구성 및 업데이트 → Codex OAuth 로그인**에서 기본 브라우저로 OpenCodex 계정 풀에 등록하거나 Pod의 기본 Codex 계정에 로그인할 수 있습니다. 승인 결과는 자동으로 전달됩니다. [기기 코드 없이 로그인하는 방법](CODEX-POOL-OAUTH.ko.md)

Windows 제어창 없이 CLI에서 직접 기본 계정에 로그인하려면 아래의 수동 콜백 방식을 사용할 수 있습니다.

서버 계정 모드에서는 첫 번째 SSH 세션에서 `cavectl login lab`을 실행하고 표시되는 URL을 브라우저에서 엽니다. 로그인 뒤 브라우저가 localhost로 이동하면 해당 주소 전체를 복사합니다. 두 번째 SSH 세션에서 다음 명령을 실행해 표준 입력에 붙여 넣고 Enter를 누릅니다. 주소에는 일회성 인증 정보가 포함되므로 명령줄 인자나 채팅에 넣지 마세요.

```bash
cavectl login-callback lab
cavectl login-status lab
caveman-client issue lab laptop --out "$HOME/laptop.caveconn"
caveman-client devices lab
```

파일 암호의 길이와 문자 조합에는 별도 제한이 없습니다. 암호를 비우면 파일을 가진 사람이 암호 없이 장치 권한을 사용할 수 있습니다. 짧거나 쉽게 추측할 수 있는 암호도 파일 보호에 취약하므로 외부에 전달할 때는 추측하기 어려운 암호를 정하고 파일과 다른 경로로 전달하세요. 장치마다 고유한 이름을 사용합니다. 일반 기기는 서버의 SSH 계정이 필요하지 않습니다. 관리 포트를 설정한 경우에만 신뢰하는 관리자에게 `issue`의 `--admin` 옵션을 사용합니다. 기기를 분실했다면 `caveman-client devices lab --revoke laptop`으로 해당 기기 키를 폐기합니다. 발급한 관리자 기기의 로그인 이름은 `admin`입니다. 기기를 폐기하면 해당 기기의 API 키와 관리 비밀번호가 함께 차단됩니다. 이미 처리 중인 요청과 SSH 인증은 별개입니다.

`issue`에 `--dry-run`을 추가하면 장치 등록이나 파일 생성 없이 Pod 설정, 장치 ID, 출력 경로 중복, 암호화와 복호화를 검사합니다. 실제 디스크 쓰기는 시험하지 않습니다. `--password-stdin`은 한 줄을 받습니다. 암호를 비울 때도 줄바꿈 한 번을 보내며, 입력 없이 파이프가 닫히면 작업을 중단합니다.

## Linux 및 WSL 클라이언트

Windows에서 관리할 때는 **원격 PC → 설치 및 연결**로 시작하세요. [관리형 설치 경로와 복원 절차](V2-PERSONAL.md)를 참고하세요. 아래 단계는 직접 설치하는 사용자용입니다. 관리형 설치와 수동 설치를 동일한 Codex 설정에 동시에 적용하지 마세요.

```bash
bash scripts/v2/install-linux.sh --client
export PATH="$HOME/.local/bin:$PATH"
caveman-client import "$HOME/laptop.caveconn"
caveman-client status
caveman-client sync
bash scripts/v2/install-linux.sh --client --enable-bridge
caveman-client apply
```

브리지를 자동 시작하려면 프로필을 가져온 뒤 `--enable-bridge`를 지정합니다. 수동으로 실행하려면 별도 터미널에서 `caveman-client bridge`를 실행하고 유지합니다. 기본 포트는 클라이언트의 `127.0.0.1:18788`입니다. 서버와 클라이언트가 같은 컴퓨터이면 다른 인스턴스의 포트와 겹치지 않는지 확인하세요. 설정 적용 전 `caveman-client port 18888`로 변경할 수 있습니다. 구성이 바뀌면 브리지를 다시 시작하고 새 Codex 세션에서 확인합니다. 실행 중인 작업은 자동으로 중단하지 않습니다.

```bash
systemctl --user status caveman-bridge.service
systemctl --user restart caveman-bridge.service
caveman-client restore
systemctl --user disable --now caveman-bridge.service
```

다른 연결로 전환할 때는 먼저 `restore`를 실행하고 `profiles`, `activate 이름`, `sync`, 브리지 재시작, `apply` 순서로 진행합니다.

## Windows에서 연결 검사와 UFW 허용

제어창에서 Pod를 설치하면 Linux 내부의 HTTPS 응답과 Windows에서 접근한 결과를 따로 확인합니다. 기존 Pod는 **내 Pod → 연결 검사**에서 다시 검사할 수 있습니다. 제어창이 SSH로 임시 전송한 관리 도구는 등록된 인증서 지문, 서비스 소유자, 컨테이너, 실제 게시 포트를 확인합니다. 일반 사용자로도 검사할 수 있으며 root 권한으로 자동 전환하지 않습니다.

root로 직접 접속하고 UFW가 활성화된 환경에서는 사용자 승인 후 해당 PC에 한해 필요한 IPv4 전달 규칙을 저장합니다. Windows가 선택한 주소와 SSH 서버가 관찰한 주소가 일치해야 합니다. 규칙에는 들어오는 인터페이스, PC 주소 한 개, 원래 서버 IP와 공개 TCP 포트, Podman 인터페이스와 변환된 포트가 함께 지정됩니다. 새 이미지로 만든 Pod는 일반·관리 포트에 맞춰 내부 수신 포트도 배정합니다. 내부 서비스와 겹치면 컨테이너 안에서만 다른 번호를 씁니다. 기존 Pod와 구버전 이미지는 기존 8080·8443 매핑을 유지합니다. 서버의 기본 차단 정책과 SSH 설정은 유지합니다.

사용자 승인으로 추가한 규칙은 `/etc/ufw/after.rules`의 `ufw-after-forward`에 `caveman-v2-` 식별자로 저장합니다. 실행 중인 규칙은 `iptables -S ufw-after-forward`에서 확인할 수 있습니다. 적용 전 문법을 검사하고 변경한 규칙만 반영합니다. **이 PC의 허용 규칙 취소…**는 해당 Pod의 현재 접속 IP에 대해 앱이 만든 규칙을 제거합니다. 재할당된 이전 IP나 수동 규칙은 관리자가 별도로 확인하세요.

인증서가 바뀌었거나 포트 매핑이 모호한 경우, 일반 계정, 비활성 UFW 및 지원하지 않는 방화벽에서는 자동 허용을 제공하지 않습니다. IP 허용은 장치 인증이나 관리 로그인을 대신하지 않습니다.

### Pod의 외부 통신

제어창의 **연결 검사 → Pod 외부 통신 설정**에서 확인합니다. DNS 조회는 컨테이너 안에서 실행하며 HTTPS 응답에는 모델 요청이 포함되지 않습니다. 기존 UFW와 Podman의 전달 규칙을 확인할 수 있는 root 계정에서만 자동 변경이 가능합니다.

- 규칙은 선택한 Pod의 인터페이스, IPv4와 MAC, 출력 인터페이스에 한정합니다. DNS가 실패했을 때는 Pod와 Linux 호스트에 공통으로 등록된 DNS에 UDP와 TCP 53만 허용합니다. HTTPS는 Linux 호스트에서 확인한 `chatgpt.com` 공인 IPv4에 TCP 443만 허용합니다. 서버 인증 Pod는 `auth.openai.com`의 공인 IPv4도 같은 조건으로 검토합니다. 두 호스트 중 하나라도 확인되지 않으면 새 허용 규칙을 적용하지 않습니다.
- IP 기반 허용이므로 같은 IP를 공유하는 다른 서비스도 접근 가능할 수 있습니다. 전체 인터넷, IPv6 또는 임의의 외부 주소를 일괄 허용하지 않습니다.
- **허용 및 자동 갱신**을 승인하면 `/etc/systemd/system/` 아래에 이 Pod의 `caveman-egress-*.timer`와 대응하는 서비스가 등록됩니다. 설치 기록을 확인한 `/root/.local/bin/cavectl`이 Pod 시작과 이미지 교체 후, 그리고 Linux에서 약 5분 간격으로 확인합니다. 승인 기록은 해당 Pod 디렉터리의 `outbound-auto.json`에 저장하며 컨테이너의 상태 볼륨과 이미지 백업에는 포함하지 않습니다.
- 저장된 범위와 일치할 때만 이 Pod의 IP·MAC과 대상 호스트의 공인 IPv4 변경을 반영합니다. DNS 서버 변경, 수동 규칙 편집, 인증서 불일치와 관리되지 않는 서비스가 감지되면 자동 변경을 보류합니다. 기존에 고정 규칙을 저장한 경우에도 자동 갱신으로 전환할 수 있습니다. [자동 갱신 운영 안내](POD-CONNECTIVITY.ko.md)
- 이 제어창이 추가한 외부 규칙은 `/etc/ufw/after.rules`에서 `caveman-out-v1-`로 구분합니다. 승인 시 확인한 대상과 적용 직전의 대상이 달라지면 중단합니다. 적용 후 검증이 실패하면 자동 복구합니다. 이 버전으로 Pod를 삭제할 때 관련 규칙도 함께 제거합니다.
- 등록 전 실제 요청 검사는 SSH 소유자가 별도 검증값을 생성합니다. 120초 이내, 해당 PC 주소에서 한 번만 모델 요청에 사용할 수 있으며 관리자 화면이나 새 기기 등록에는 사용할 수 없습니다. 검사가 끝나면 검증값을 제거합니다. 이 기능은 새 Pod 이미지에서 지원됩니다.

## 이전 서비스 복구

Podman 4.9에서 이전 Quadlet의 프록시 설정을 해석하지 못했다면 같은 계정으로 해당 배포본의 관리 도구를 갱신하고 기존 Pod를 시작합니다. 일반 서비스의 포트 충돌이나 외부 네트워크 문제는 별도로 확인하세요.

```sh
bash scripts/v2/install-linux.sh --server --control-only
cavectl list
cavectl start lab
```

상태가 `missing`이면 systemd에 서비스가 생성되지 않은 상태입니다. 시작할 때 검증된 이전 설정을 `PodmanArgs=--http-proxy=false` 형식으로 바꾸고 다시 로드합니다. 실행 중이거나 등록 정보가 다른 서비스의 설정은 변경하지 않습니다.

## Pod 삭제 및 데이터 보관

Windows 제어창에서는 **내 Pod → Pod 삭제…**를 이용합니다. 이 버전의 관리 도구를 설치한 Linux 호스트에서는 Pod 소유자가 `cavectl list --json`으로 이름과 `fingerprint_sha256`을 확인하고 아래 명령의 `lab` 두 곳과 지문 값을 바꿔 실행할 수 있습니다.

```sh
cavectl delete lab --confirm lab --fingerprint '목록에서 확인한 64자리 지문'
```

CLI에서 이미지를 함께 정리하려면 삭제 명령 끝에 `--remove-image`를 추가하세요. 기본 동작은 이미지 보존입니다. 등록 해제 후 다른 Pod의 저장된 이미지와 실행 중인 컨테이너, 중지된 컨테이너를 확인합니다. 배포 시 확인한 단일 태그와 이미지 ID가 일치하고 참조가 없을 때만 ID를 지정해 정리합니다. 강제 삭제와 저장소 일괄 정리는 실행하지 않습니다.

`--json` 출력의 `image_cleanup`은 정리 결과를 나타냅니다. `removed`는 제거, `absent`는 이미 없음, `kept`는 보존 선택입니다. `shared_pod`와 `shared_container`는 다른 사용처가 있다는 뜻입니다. `custom`과 `other_tags`는 보호 대상이며, `failed`와 `unverified`는 정리나 확인에 실패한 경우입니다. 이미지 정리가 실패해도 완료된 등록 해제는 유지합니다.

삭제는 해당 Pod의 요청이 끝날 때까지 최대 30분 기다린 뒤 서비스 등록과 컨테이너를 제거합니다. 이름과 인증서 지문이 선택 당시와 다르거나 다른 서비스가 같은 이름을 사용하면 삭제하지 않습니다. 제어창에서 이 Pod에 추가한 허용 규칙은 함께 정리합니다. 다른 Pod, 공유 이미지, 수동 방화벽 규칙과 기기의 앱 설정은 유지합니다.

보관본은 SSH 계정 홈의 `~/.local/share/caveman/deleted/` 아래에 매번 새 폴더로 만들어집니다. `instance/`에는 원래의 로그인, 사용 기록, 장치, 인증서와 백업이 들어 있고 `quadlet.backup`에는 서비스 정의가 있습니다. 이 경로는 소유자만 접근하도록 유지하고 공개 저장소에 올리지 마세요. 이 작업만으로 데이터가 차지하던 용량이 줄지는 않습니다.

## 이미지 업데이트와 복구

```bash
cavectl status lab --json
cavectl update lab --check --json
cavectl update lab --latest
cavectl update lab --image ghcr.io/codeki0303/caveman-opencodex-stack:stable
cavectl rollback lab --image-only
cavectl doctor
```

패치된 `cavectl update lab --check`는 설치 버전과 npm 최신 안정판을 비교합니다. `cavectl update lab`과 `--latest`는 실행 시 다시 조회하고 차이가 있을 때만 배포합니다. 기존 명령을 예약해 두었다면 이 동작 변경에 주의하세요.
저장소나 로컬에 있는 특정 이미지를 쓰려면 `--image`를 명시하세요. 이 경우 npm 조회는 생략합니다.
[온라인 업데이트와 복구](POD-UPDATES.ko.md)

서버가 정상 실행 중일 때 업데이트 및 롤백할 수 있습니다. 새 이미지의 Pod Codex 실행을 먼저 확인하고 이전 이미지를 보관합니다. 유지 관리 중에는 새 요청에 503을 반환하고 진행 중인 요청이 끝날 때까지 최대 30분 기다립니다. 시간이 지나도 요청이 남아 있으면 서비스를 실행한 상태로 작업을 취소합니다. 새 버전이 준비되지 않으면 이전 설정과 상태 복원을 시도합니다.

**현재 연결을 유지하는 이전 이미지 전환**은 `cavectl rollback lab --image-only`입니다. 업데이트 후 추가한 공급자와 계정도 계속 사용합니다. 기존 명령 `cavectl rollback lab`은 이미지와 상태를 모두 백업 시점으로 돌립니다. 데이터까지 복원할 때만 사용하세요. 제어창에서는 **고급 → 전체 복원**에 해당합니다.

일반 업데이트와 이전 이미지 전환은 서비스 중지 전에 OpenCodex 설정과 실제 로드된 공급자를 확인합니다. 이 Pod의 상태 복사본으로 후보 이미지를 시작한 뒤 원래 공급자, 로컬 모델의 주소·인증·선택 모델·컨텍스트, 계정 및 기기별 설정을 다시 대조합니다. 검사 중에는 게이트웨이가 유지 관리 모드를 유지합니다. 불일치가 확인되면 교체 직전 이미지와 원래 상태 폴더로 복구합니다. 현재 이미지와 설정의 백업 및 새 작업용 복사본을 보관할 디스크 공간이 필요합니다.

제어창은 선택한 Pod의 인증서 지문을 전달합니다. CLI에서도 `update`와 `rollback`에 `--fingerprint` 옵션을 사용해 대상을 고정할 수 있습니다. 상태 대조 자체는 모델에 요청을 보내지 않습니다. [이미지 교체와 연결 확인](KEEP-CONNECTIONS.ko.md)

**진행 중인 요청을 중단해도 되는 경우에만** `cavectl update lab --force`를 실행하세요. 게이트웨이가 유지 관리 모드에 들어간 것을 확인한 직후 요청이 끝나기를 기다리지 않고 서비스를 중지합니다. 처리 중인 세션과 스트리밍 응답이 끊어지며 사용자가 다시 요청해야 할 수 있습니다. 이 옵션은 업데이트에만 적용됩니다. 이미지 검증, 백업, 재시작 후 상태 확인 절차는 그대로 수행합니다.

인스턴스별로 최근 성공한 백업 2개를 남깁니다. 백업에는 이미지와 인증 정보가 들어 있는 상태 디렉터리가 포함됩니다. CCR 데이터베이스와 일시 파일은 제외합니다. 기기 키 목록과 TLS 키는 롤백으로 되돌리지 않습니다. 수동 제어에는 `cavectl start lab`, `stop lab`, `restart lab`을 사용합니다. 일반 계정의 로그는 `journalctl --user -u caveman-lab.service`, root 소유 시스템 서비스의 로그는 `journalctl --system -u caveman-lab.service`로 확인합니다.

## SSH 호스트 또는 WSL에 이미 설치된 Codex

호스트에서 실행하는 Codex와 Pod 내부의 로그인용 Codex는 별도로 관리합니다. 호스트에서 아래 명령을 실행하면 PATH, 사용자 npm 경로, NVM을 조회합니다. SSH 비대화식 세션에서 특정 설치본을 사용하려면 `CAVEMAN_CODEX_PATH`에 해당 `bin/codex`의 절대 경로를 지정합니다.

```bash
cavectl host-codex status --json
cavectl host-codex update
cavectl host-codex update --version 0.177.3
```

호스트 갱신은 기존 사용자 소유의 npm `@openai/codex` 설치만 지원합니다. 새 패키지를 별도 디렉터리에 설치하고 버전을 확인한 후 원자적으로 교환합니다. 고정 버전은 예시입니다. 생략하면 npm의 최신 안정판을 조회합니다. 이미 root로 관리하는 설치는 명시적인 `CAVEMAN_CODEX_PATH`와 root 소유의 안전한 경로, 같은 디렉터리의 node·npm이 필요합니다. 도구가 권한을 높이지 않습니다. Pod 버전은 `cavectl status lab`에서 확인하고 이미지 업데이트로 변경합니다.

## 경로와 이전 버전 공존

- 일반 계정의 도구는 `~/.local/bin/`, 인스턴스 상태는 `~/.local/share/caveman/instances/이름/`, 사용자 Quadlet은 `~/.config/containers/systemd/caveman-이름.container`에 있습니다. 서비스는 `systemctl --user`로 관리합니다.
- root의 도구는 `/root/.local/bin/`, 인스턴스 상태는 `/root/.local/share/caveman/instances/이름/`, 시스템 Quadlet은 `/etc/containers/systemd/caveman-이름.container`에 있습니다. 서비스는 `systemctl --system`으로 관리합니다.
- 브리지 사용자 서비스는 `~/.config/systemd/user/caveman-bridge.service`입니다. Linux 연결 프로필은 기본적으로 `~/.config/caveman-client/`에 저장합니다.
- 기존 rootful 스택, v1 서비스, Node.js 설정이나 로그인 상태를 자동으로 옮기거나 지우지 않습니다. 다른 이름과 비어 있는 포트로 v2를 설치하고 별도 연결 파일로 검증하세요. 이름과 포트가 겹치면 설치를 중단합니다.

## 사내 프록시와 추가 신뢰 인증서

Alpha.11부터 **프록시 및 CA** 또는 **외부 통신 및 CA → CA 인증서 첨부…**에서 조직의 공개 CA를 추가할 수 있습니다. 기존 프록시를 유지하거나 일반 계정의 새 프록시와 함께 적용할 수 있습니다. [파일 형식과 확인 절차](CAVECODEX-HUB.ko.md)를 참고하세요.

임시 검사는 선택한 Pod에서 일회용 CA 목록을 사용합니다. 승인한 인증서 묶음은 설치 계정의 해당 Pod 디렉터리에 `certs/hub-ca-v1-*.crt`로 저장합니다. 같은 디렉터리의 `server.crt`와 수동으로 추가한 인증서는 변경하지 않습니다. Hub가 관리하는 파일을 편집하지 마세요. 교체하거나 제거할 때는 제어창을 사용합니다.

Windows 제어창의 **내 서버 선택 → 연결 검사 → 프록시 및 CA**로 일반 사용자 Pod에 HTTPS 프록시를 설정할 수 있습니다. 같은 LAN에서 Pod를 설치한 계정으로 직접 SSH 접속하세요. 검사와 변경에는 현재 Windows 패키지에 동봉한 검증된 Linux 도구를 일시적으로 사용합니다. 서버 이미지를 교체하지 않습니다.

- SSH 세션의 `https_proxy`, `HTTPS_PROXY`, `all_proxy`, `ALL_PROXY` 순서로 비어 있지 않은 값을 찾습니다. 대화형 터미널에만 등록한 주소라면 제어창에서 직접 입력합니다.
- 사용자 이름이나 암호, 경로가 없는 HTTP·HTTPS 프록시 주소를 지원합니다. `HTTP_PROXY`만 설정한 경우에는 값을 직접 확인하세요. 인증정보가 포함된 주소는 제어창에 보내지 않습니다.
- **검사 후 적용…**은 로그인 없이 `chatgpt.com`과 서버 인증에 필요한 `auth.openai.com`에 HEAD 요청을 보냅니다. 모든 대상의 응답이 2xx 또는 3xx여야 저장합니다. 적용 전에 기존 `NO_PROXY`에서 제외한 주소를 확인하세요. 설정을 저장하면 해당 Pod의 다른 HTTPS 요청에도 적용될 수 있습니다.
- Hub에서 관리하는 설정은 **이전 설정 복원…**으로 되돌립니다. 기존 파일을 직접 편집했다면 수동 설정을 유지합니다. 아래 절차는 직접 관리하는 설정과 조직의 추가 인증서에 해당합니다.

인스턴스는 기본적으로 호스트의 프록시 환경 변수를 상속하지 않습니다. 내부 프록시가 필요하면 SSH 계정만 읽을 수 있는 일반 파일에 명시합니다. 아래 예시에서 주소와 도메인을 사내 값으로 바꾸세요. 암호가 있다면 명령행·셸 기록에 남기지 말고 권한을 제한한 파일에 직접 입력하세요.

```text
HTTP_PROXY=http://proxy.office.example:3128
HTTPS_PROXY=http://proxy.office.example:3128
NO_PROXY=.office.example,192.168.1.30
```

```bash
chmod 600 "$HOME/office.env"
cavectl install office --bind 192.168.1.20 \
  --proxy-file "$HOME/office.env" \
  --ca-cert "$HOME/office-root.crt"
```

- 프록시와 추가 CA는 각각 선택 사항입니다. `--ca-cert`는 반복해서 지정할 수 있으며 파일마다 유효한 PEM CA 공개 인증서 한 장이 필요합니다. 프록시용 인증서를 게이트웨이의 서버 인증서로 사용하지 마세요.
- 파일은 `KEY=VALUE` 형식입니다. 세 가지 변수의 대문자 또는 소문자 표기를 허용합니다. 같은 이름을 중복 지정하거나 셸 명령·변수 치환·따옴표를 사용하지 마세요. URL의 사용자 이름과 암호에 포함된 특수 문자는 퍼센트 인코딩하세요. 프록시 환경 변수는 해당 Pod의 프로세스와 관리자용 컨테이너 검사에서 확인될 수 있습니다.
- 원본 설정은 인스턴스 디렉터리의 `upstream.env`에 복사됩니다. 설치 후 이 복사본을 편집하고 `cavectl restart office`를 실행하면 유효성을 확인한 뒤 서비스를 재시작합니다. 자동으로 만드는 `runtime-proxy.env`는 직접 편집하지 마세요. 대문자와 소문자 환경 변수를 함께 설정하며 사용자 목록에 `localhost`, `127.0.0.1`, `::1`, `host.containers.internal`을 합칩니다. 이미지 업데이트와 롤백은 사용자 설정과 추가 CA를 유지합니다.
- 신뢰한 인증서는 인스턴스의 `certs/upstream-0.crt` 등으로 복사합니다. 감독 프로세스가 시작할 때 `certs/`의 공개 `.crt`, `.pem` 파일을 시스템 신뢰 목록과 합칩니다. 게이트웨이의 `server.crt`는 제외합니다. 이미지 저장소 접근과 빌드 과정의 프록시·신뢰 목록은 호스트에서 별도로 구성합니다.

### 같은 호스트의 외부 제공자 연결

컨테이너 안에서 `127.0.0.1`은 해당 컨테이너를 가리킵니다. Podman이 호스트 게이트웨이를 확인할 수 있는 환경에서는 `host.containers.internal`을 외부 제공자 URL의 호스트 이름으로 쓸 수 있습니다. 예를 들어 제공자가 해당 경로에서 요청을 받도록 구성되어 있으면 `https://host.containers.internal:9443/v1`을 사용합니다. TLS 인증서 이름도 일치해야 합니다.

기본 slirp4netns 게이트웨이는 보통 `10.0.2.2`입니다. 호스트의 루프백 전용 서비스에 광범위한 접근을 허용하는 `allow_host_loopback=true`는 설정하지 않습니다. 내부 이름이 없거나 루프백 전용 서비스에 연결할 수 없다면 제공자를 신뢰하는 사설 IP의 지정 포트에서만 수신하도록 구성하고 해당 주소를 `NO_PROXY`에 명시하세요. [Podman 호스트 이름 처리](https://docs.podman.io/en/latest/markdown/podman-run.1.html#add-host-host-host-ip)와 [slirp4netns 네트워크 옵션](https://docs.podman.io/en/v5.4.2/markdown/podman-run.1.html#network-mode-net)을 참고하세요.
