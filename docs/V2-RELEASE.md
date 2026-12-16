# CaveCodex Hub v2.0.0-alpha.11 · Pod에 CA 인증서 첨부

**Windows 제어창에서 조직의 공개 CA를 선택해 기존 Pod에 적용할 수 있습니다.** 프록시에서 인증서 검증 오류가 발생하면 같은 화면에서 파일을 첨부하세요. 서버 이미지, 로그인과 기기 등록을 유지하며 별도 스크립트가 필요 없습니다.

## 설치와 업데이트

| 사용 환경 | 받을 파일 |
| --- | --- |
| Alpha.10 전체 폴더가 있음 | [Windows x64 패치](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.11/caveman-windows-alpha10-patch.zip) |
| 처음 설치하거나 다른 버전에서 업데이트 | [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.11/caveman-windows-x86_64.zip) |
| Linux에 직접 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.11/caveman-linux-x86_64.tar.gz) · [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.11/server.oci.tar) |

기존 제어창에서 작업을 마친 후 창을 닫으세요. 패치는 **Alpha.10 전체 폴더의 복사본에 모두 덮어쓰고**, 전체 ZIP은 새 폴더에 풉니다. `CaveCodex Hub.exe`와 동봉된 `caveman-linux-x86_64.tar.gz`를 같은 폴더에 두세요.

## CA 적용하기

1. **SSH로 내 서버 준비 → 접속 확인**에서 Pod를 설치한 계정으로 접속합니다. **내 서버 선택**에서 해당 Pod의 **연결 검사**를 누르세요.
2. **프록시 및 CA** 또는 **외부 통신 및 CA**를 열고 **CA 인증서 첨부…**를 선택하세요. 외부 연결이 실패하면 프록시 화면이 바로 열릴 수 있습니다.
3. 조직에서 받은 CRT·CER·PEM·DER 파일을 선택하세요. 이름과 만료일을 확인하고 승인창의 SHA-256 지문을 조직에서 제공한 값과 대조하세요.
4. **프록시와 CA 검사 후 적용…**으로 두 설정을 함께 적용합니다. 기존 경로를 유지하려면 **CA만 적용…** 또는 **CA 검사 후 적용…**을 사용하세요.
5. Hub가 임시 HTTPS 검사에 성공한 뒤 선택한 Pod만 다시 시작합니다. 적용 후 검사에 실패하면 이전 설정 복구를 시도합니다. 이후 **CA 교체…** 또는 **CA 제거…**로 관리할 수 있습니다.

## 신뢰 범위

- 한 파일에 유효한 X.509 공개 CA 최대 4장, PEM 변환 후에도 128 KiB 이하를 지원합니다. 개인키, PFX·P12, 일반 서버 인증서와 만료된 CA는 받지 않습니다.
- 선택한 Pod의 다른 HTTPS 서비스도 이 CA를 신뢰할 수 있습니다. Windows 및 Linux의 시스템 신뢰 저장소, 방화벽 규칙, 기존 Pod의 `server.crt`는 변경하지 않습니다.
- 직접 편집한 파일은 덮어쓰지 않습니다. 프록시 주소만 복원하는 동작과 CA 제거는 독립적입니다. Windows 실행 파일에는 코드 서명이 없습니다.

## 검증 범위

Windows의 격리된 제어창과 Ubuntu 24.04의 일반 사용자 Podman 환경에서 시험했습니다. Alpha.10에서 설치한 Pod와 시험용 프록시, 시험용 HTTPS 서버로 인증서 오류를 재현하고, 첨부·교체·제거와 실패 시 복원을 확인했습니다. 운영 계정과 유료 모델 요청은 사용하지 않았습니다.

[사용 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.11/docs/CAVECODEX-HUB.ko.md) · [변경 기록](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.11/CHANGELOG.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.11/SHA256SUMS) · [태그의 체크섬](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.11/release/v2.0.0-alpha.11/SHA256SUMS)
