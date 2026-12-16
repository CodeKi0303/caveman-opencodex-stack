# CaveCodex Hub v2.0.0-alpha.10 · 일반 사용자 Pod의 HTTPS 프록시

**Linux에서는 접속되지만 Pod에서 `ECONNRESET`이 발생한다면 제어창에서 프록시를 검사하세요.** 일반 Linux 계정의 Pod에 HTTPS 프록시를 적용하고 원래 설정으로 복원할 수 있습니다. 서버 이미지는 Alpha.9와 같으며 기존 Pod나 Codex를 다시 설치할 필요가 없습니다.

## 설치와 업데이트

| 사용 환경 | 받을 파일 |
| --- | --- |
| Alpha.9 전체 폴더가 있음 | [Windows x64 패치](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.10/caveman-windows-alpha9-patch.zip) |
| 처음 설치하거나 다른 버전에서 업데이트 | [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.10/caveman-windows-x86_64.zip) |
| Linux에 직접 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.10/caveman-linux-x86_64.tar.gz) · [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.10/server.oci.tar) |

Windows에서 진행 중인 작업을 마치고 기존 제어창을 닫으세요. 패치는 **Alpha.9 전체 폴더의 복사본에 덮어쓰고**, 전체 ZIP은 새 폴더에 풉니다. `caveman-linux-x86_64.tar.gz`도 함께 교체해야 합니다. `CaveCodex Hub.exe`를 실행하세요. 사용 중인 브리지와 로그인은 유지할 수 있습니다.

## 기존 Pod에서 사용하기

1. **SSH로 내 서버 준비 → 접속 확인**에서 Pod를 설치한 일반 Linux 계정으로 접속하세요. 기존 Pod를 선택하고 **연결 검사**를 누르세요.
2. 이 PC에서 Pod까지 연결됐으나 외부 통신이 실패하면 프록시 화면이 열립니다. 감지한 주소를 확인하세요. SSH 환경에 값이 없다면 조직에서 허용한 주소를 직접 입력할 수 있습니다.
3. **검사 후 적용…**을 선택하면 먼저 임시로 HTTPS 연결을 시험합니다. 성공하면 선택한 Pod의 설정을 저장하고 해당 Pod만 다시 시작합니다. 이때 연결이 잠시 중단될 수 있습니다. 재시작 직후 검사에 실패하면 이전 설정 복구를 시도합니다.
4. 연결 검사에서 **서버에서 외부로**를 확인하세요. 되돌리려면 **프록시 설정 → 이전 설정 복원…**을 선택합니다.

제어창은 일반 사용자 Pod의 UFW를 변경하지 않습니다. 인증정보가 없는 HTTP·HTTPS 프록시 주소를 지원합니다. 해당 Pod의 다른 모델 서비스에도 프록시가 적용될 수 있습니다. 수동으로 편집한 설정은 덮어쓰지 않습니다. 프록시 검사에는 모델 사용량이 발생하지 않습니다.

## 검증 범위

Windows의 격리된 제어창과 Ubuntu 24.04의 별도 네트워크에서 시험했습니다. 실제 rootless Podman과 기존 배포 이미지에 시험용 HTTPS 응답 서버와 프록시를 연결해 연결 끊김, 적용, 설정 복원, 재시작 실패를 확인했습니다. 운영 계정이나 유료 모델 요청은 사용하지 않았습니다. Windows 실행 파일은 서명되지 않았습니다.

[사용 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.10/docs/CAVECODEX-HUB.ko.md) · [변경 기록](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.10/CHANGELOG.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.10/SHA256SUMS) · [태그의 체크섬](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.10/release/v2.0.0-alpha.10/SHA256SUMS)
