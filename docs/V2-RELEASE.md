# CaveCodex Hub v2.0.0-alpha.12 · Pod 구성 요소 온라인 업데이트

**Windows 제어창에서 실행 중인 Pod의 설치 버전과 npm 최신 안정 버전을 비교하고 업데이트할 수 있습니다.** OpenCodex, Caveman CLI, Pod용 Codex CLI를 조회하며 Bun은 해당 OpenCodex가 요구하는 버전에 맞춥니다.

## 설치와 업데이트

| 사용 환경 | 받을 파일 |
| --- | --- |
| Alpha.11 전체 폴더가 있음 | [Windows x64 패치 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.12/caveman-windows-alpha11-patch.zip) |
| 처음 설치하거나 다른 버전에서 업데이트 | [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.12/caveman-windows-x86_64.zip) |
| Linux에 직접 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.12/caveman-linux-x86_64.tar.gz) · [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.12/server.oci.tar) |

진행 중인 작업을 마치고 기존 제어창을 닫으세요. 패치는 **Alpha.11 전체 폴더의 복사본**에 모두 덮어씁니다. 전체 ZIP은 새 폴더에 풉니다. `CaveCodex Hub.exe`와 동봉한 `caveman-linux-x86_64.tar.gz`를 같은 폴더에 두세요.

## 기존 Pod 업데이트하기

1. **CaveCodex Hub.exe → SSH로 내 서버 준비 → 접속 확인**에서 Pod를 설치한 계정으로 접속합니다.
2. 실행 중인 Pod를 선택하고 **Pod 구성 및 업데이트 → 업데이트 확인**을 눌러 현재 버전과 업데이트할 버전을 확인합니다.
3. **업데이트 및 복구 검토**에서 **서버 이미지 칸을 비우고** **백업 후 업데이트…**를 선택합니다. 대상을 확인하고 승인하면 서버가 최신 버전을 다시 조회합니다.
4. 변경이 있으면 서버가 새 이미지를 빌드하고 검증한 뒤 기존 상태를 백업하고 전환합니다. 연결이 잠시 끊길 수 있습니다. 작업이 끝날 때까지 SSH 연결과 제어창을 유지하세요.

모두 최신이면 빌드와 재시작을 건너뜁니다. 조회나 빌드가 실패하면 기존 Pod가 계속 실행됩니다. 전환 후 계정이나 공유 모델 연결을 확인할 수 없으면 이전 상태로 복구를 시도합니다.

## 적용 범위

- 새 Pod는 동봉 이미지로 설치합니다. 특정 이미지로 전환하려면 **서버 이미지**에 신뢰할 수 있는 태그나 다이제스트를 직접 입력하세요.
- 서버에서 npm에 접근할 수 있어야 합니다. Caveman 바이너리를 새로 설치할 때는 GitHub 릴리스에도 접근할 수 있어야 합니다. 선택한 Pod의 프록시와 추가 CA 설정을 사용합니다.
- 제어창에서 승인할 때 한 번 적용합니다. 백그라운드 예약은 등록하지 않습니다. Windows와 WSL에서 사용하는 Codex CLI는 **기기 설정**에서 따로 갱신하세요.

## 검증 범위

실제 npm 조회와 임시 디렉터리 설치를 확인했습니다. 모의 환경에서 버전 비교, 변경 없는 재실행, 실패 시 서비스 유지 및 복구를 검사했습니다. 실제 Windows 제어창과 Podman 서버를 연결한 전체 절차는 검증하지 않았습니다. Windows 실행 파일은 서명되지 않은 시험판입니다.

[업데이트와 복구 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.12/docs/POD-UPDATES.ko.md) · [변경 기록](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.12/CHANGELOG.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.12/SHA256SUMS)
