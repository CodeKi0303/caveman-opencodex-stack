# Caveman v2.0.0-alpha.7 프리릴리스

## 처음 설치한다면

[Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.7/caveman-windows-x86_64.zip)을 새 폴더에 풀고 **ControlRoom.exe**를 여세요. 제어창, 브리지, OpenCodex 대시보드, Linux 도구와 서버 이미지, Windows·Linux x64용 Codex CLI 0.177.4가 포함됩니다.

- **연결 파일이 있으면** 내 기기용 `.caveconn`으로 시작합니다.
- **SSH 접속만 가능하면** **SSH로 내 서버 준비 → 접속 확인 → 설치하고 이 PC 연결**을 누릅니다. 이미 Pod가 있다면 목록에서 선택해 **이 PC 연결**을 누릅니다.

## Alpha.6에서 달라진 점

- **설치하고 이 PC 연결**을 누르면 개인 Pod 생성, 빈 포트 선택, 연결 검사, 기기 등록과 모델 동기화가 이어집니다. 이미 실행 중인 Pod는 **이 PC 연결**을 선택하세요.
- Windows와 WSL, 원격 Linux에서 Codex CLI를 설치하고 기기별로 로그인하거나 업데이트할 수 있습니다. 새 설치에는 Node.js와 npm이 필요 없습니다.
- **Pod 로그인**에서 계정 풀과 Pod 기본 계정의 브라우저 로그인을 지원합니다. 기기별 CLI 로그인은 선택한 기기에 저장됩니다.
- 지원되는 Linux UFW 환경에서는 설치 승인 범위에서 이 PC의 접속과 해당 Pod의 외부 통신을 설정합니다. 대상 주소가 바뀌면 허용한 범위 안에서 외부 규칙을 갱신합니다.
- Pod 이미지 업데이트 시 기존 계정과 로컬 모델 연결을 보존하고, 모델 화면에서 컨텍스트 크기와 자동 압축 기준을 확인할 수 있습니다.

## 업데이트

**기존 Alpha.6 사용자**는 작업을 저장하고 제어창을 닫은 뒤, 기존 전체 폴더의 복사본에 [Alpha.6용 패치](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.7/caveman-windows-alpha6-patch.zip)를 풀어도 됩니다. 패치에는 Codex CLI 패키지와 서버 이미지가 들어 있지 않습니다. CLI 신규 설치에 필요한 인터넷 연결이 어렵다면 전체 ZIP을 사용하세요.

**CLI 업데이트**는 **내 기기 → 기기 선택 → 기기 설정**에서 실행합니다. 기본값은 온라인 최신 안정 버전입니다. 전체 ZIP에서 관리형 CLI의 특정 버전을 `0.177.4`로 지정하면 동봉 파일로 갱신할 수 있습니다. 기존 Windows npm 설치는 지원되는 기존 업데이트 방식을 사용합니다.

**Linux에서 직접 설치**하려면 [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.7/caveman-linux-x86_64.tar.gz)와 [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.7/server.oci.tar)를 받으세요. 서버 이미지는 Alpha.6과 동일하며 태그는 `localhost/caveman-stack:v2.0.0-alpha.6`입니다. Alpha.6 Pod는 이번 업데이트를 위해 이미지를 교체하거나 다시 만들 필요가 없습니다.

## 검증과 주의사항

Windows와 격리된 Ubuntu 24.04에서 npm 없는 설치와 0.177.3 → 0.177.4 업데이트를 확인했습니다. Ubuntu에서는 실제 Codex CLI와 모의 HTTPS 서버로 압축을 켜고 끈 경우의 응답을 모두 검증했습니다. 실제 계정 승인과 외부 모델 호출은 포함하지 않았습니다.

Windows 실행 파일은 서명되지 않은 시험판입니다. 방화벽 자동 설정은 직접 SSH로 연결한 root 계정과 지원되는 UFW 환경에서만 적용됩니다. 기기별 인증 전달을 선택하면 요청 시 기기의 인증 정보가 Pod에 전달될 수 있으므로 신뢰하는 서버에서만 사용하세요.

[빠른 시작](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.7/docs/QUICK-SETUP.ko.md) · [검증 범위](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.7/docs/QUICK-SETUP-VERIFICATION.ko.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.7/SHA256SUMS) · [태그에 기록한 체크섬](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.7/release/v2.0.0-alpha.7/SHA256SUMS)
