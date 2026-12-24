# CaveCodex Hub v2.0.0-alpha.15 · 기기별 모델 진단과 강제 동기화

설정의 따옴표나 주석만 바뀐 경우에는 충돌로 처리하지 않습니다. 모델을 직접 바꾼 경우, Pod의 변경 번호가 이전으로 돌아간 경우, 설정 파일을 읽지 못하는 경우를 구분해 안내합니다.

## 다운로드

| 사용 환경 | 받을 파일 |
| --- | --- |
| Alpha.14 전체 폴더가 있음 | [Windows x64 패치 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/caveman-windows-alpha14-patch.zip) |
| 처음 설치하거나 다른 버전에서 업데이트 | [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/caveman-windows-x86_64.zip) |
| Linux에 직접 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/caveman-linux-x86_64.tar.gz) · [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/server.oci.tar) |

진행 중인 작업을 마친 뒤 제어창과 트레이의 브리지를 종료하세요. 패치는 **Alpha.14 전체 폴더의 복사본**에 모두 덮어씁니다. 전체 ZIP은 새 폴더에 풉니다. Windows 실행 파일에는 코드 서명이 없습니다.

## 기기별 동기화

1. Windows에서 **모델 및 동기화 → 내 기기별 반영 상태 → 이 PC**를 확인합니다.
2. SSH Linux 또는 WSL 기기는 해당 **기기 설정**을 엽니다. Alpha.14 클라이언트라면 **설치 및 연결…**로 갱신한 뒤 **상태 확인**을 누릅니다.
3. 표시된 모델과 기기를 확인하고 로컬 변경을 덮어쓰려는 경우에만 **강제 동기화…**를 승인합니다. 완료 후 새 Codex 세션에서 확인하세요.

## 적용 범위

선택한 기기의 `config.toml`과 `managed.json`을 `sync-backups`에 보관한 뒤 기본 모델과 Hub가 관리하는 연결 설정을 다시 적용합니다. 다른 기기나 Pod의 기본값은 바뀌지 않습니다. 손상된 설정 파일, 변경된 활성 프로필, 사용할 수 없는 모델은 먼저 해결하세요.

Alpha.15는 Windows Hub와 Linux 클라이언트를 갱신합니다. Alpha.14에서 사용하던 Pod 이미지와 관리 도구 `cavectl`은 그대로 사용합니다.

## English

Exit Hub and the tray bridge. Extract the patch over a copy of the complete Alpha.14 folder only. For other versions, extract the full ZIP to a new folder. No Pod image update is required.

Check **Models & sync → Device sync**. For an older Linux or WSL client, use **Install and link…** in Device settings, then **Check status**. Confirm **Force sync…** only to replace managed overrides on the selected device. The client backs up its configuration and journal in `sync-backups` first. Keep those files private.

On a manually installed Linux client, run `caveman-client sync-settings --check` to diagnose without writing settings. Use `caveman-client sync-settings --force --confirm` to approve replacement on this device.

[기기 연결 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.15/docs/CAVECODEX-HUB.ko.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.15/SHA256SUMS)
