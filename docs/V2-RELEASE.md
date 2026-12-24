# CaveCodex Hub v2.0.0-alpha.14 · 외부 기기 재연결

기존 Pod에 등록된 원격 Linux·WSL 기기를 다시 추가할 때 저장된 주소나 인증 정보 차이를 모두 ‘다른 Pod’로 표시하던 문제를 수정했습니다.

## 다운로드

| 사용 환경 | 받을 파일 |
| --- | --- |
| Alpha.13 전체 폴더가 있음 | [Windows x64 패치 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.14/caveman-windows-alpha13-patch.zip) |
| 처음 설치하거나 다른 버전에서 업데이트 | [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.14/caveman-windows-x86_64.zip) |
| Linux에 직접 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.14/caveman-linux-x86_64.tar.gz) · [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.14/server.oci.tar) |

진행 중인 작업을 마친 뒤 제어창과 트레이의 브리지를 종료하세요. 패치는 **Alpha.13 전체 폴더의 복사본**에 모두 덮어씁니다. 전체 ZIP은 새 폴더에 풉니다. Windows 실행 파일에는 코드 서명이 없습니다.

## 기존 기기 다시 연결하기

1. **CaveCodex Hub.exe**를 열고 원래 사용하던 Pod의 Windows 연결을 선택합니다.
2. **기기 추가**에서 기존 SSH 계정 또는 WSL 배포판을 선택하고 **상태 확인**을 누릅니다.
3. **설치 및 연결…**을 누르면 기존 등록과 브리지를 확인합니다. 정상 연결은 재설치 없이 목록에 표시하고, 인증서·인증 방식과 사용자 그룹의 등록이 확인되면 오래된 연결 기록을 복구합니다.
4. 별도 **새 등록** 확인창은 기존 등록을 재사용할 수 없는 경우에 표시됩니다. Hub만 업데이트했다면 **아니요**를 누르고 기존 Windows 연결과 SSH 계정을 먼저 확인하세요. 새 등록을 승인하면 이전 프로필을 보관하고 새 기기 ID로 전환합니다.

## 적용 범위

이 수정은 Windows 제어창과 제어창이 SSH·WSL로 실행하는 연결 도구에 적용됩니다. Alpha.13의 Linux 아카이브와 서버 이미지를 그대로 사용하므로 Pod를 재설치하거나 갱신할 필요가 없습니다. 다른 Pod나 사용자 그룹으로 확인되면 기존 연결을 유지합니다. 수동 설치와 SSH 소유자 등록은 기존 절차를 사용합니다.

[기기 연결 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.14/docs/CAVECODEX-HUB.ko.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.14/SHA256SUMS)
