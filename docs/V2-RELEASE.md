# CaveCodex Hub v2.0.0-alpha.9 · Rust 네이티브 제어창

**Windows 메인 제어창을 Rust와 Windows 기본 컨트롤로 옮겼습니다.** 제어창과 브리지는 WebView2 없이 실행됩니다. 원본 OpenCodex 대시보드는 기존과 같은 별도 WebView2 창으로 열립니다.

## 설치와 업데이트

| 사용 환경 | 받을 파일 |
| --- | --- |
| 처음 설치하거나 Alpha.6 이하를 사용 중 | [Windows x64 전체 ZIP · 792 MB](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.9/caveman-windows-x86_64.zip) |
| 기존 Alpha.7 또는 Alpha.8 전체 폴더가 있음 | [Windows 업데이트 패치 · 7.2 MB](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.9/caveman-windows-alpha7-alpha8-patch.zip) |
| Linux에서 직접 서버를 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.9/caveman-linux-x86_64.tar.gz)와 [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.9/server.oci.tar) |

Windows에서는 기존 제어창에서 진행 중인 작업을 마치고 창을 닫으세요. 전체 ZIP은 새 폴더에 풀고, 패치는 기존 전체 폴더의 복사본에 풉니다. `CaveCodex Hub.exe`를 실행하세요. `ControlRoom.exe`도 동일한 제어창을 엽니다. 기존 브리지와 로그인, 저장된 연결을 유지할 수 있습니다.

## Alpha.7 이후 달라진 점

- 메인 화면에서 한글 입력, Tab·Shift+Tab 이동, Esc로 돌아가기와 좁은 창의 기기 메뉴를 지원합니다.
- 모델 목록을 묶어서 읽고 변경된 경우에 갱신합니다. 상태 확인 때문에 입력이나 클릭이 끊기는 문제를 수정했습니다.
- 같은 Pod를 쓰는 Linux 기기가 다른 사용자 그룹에 등록돼 있으면 **기기 추가 → 다른 Linux PC → 상태 확인**에서 복구할 수 있습니다. SSH 계정이 해당 Pod의 소유자이고 서버 인증서와 기기 등록이 확인될 때만 제안합니다. 승인하면 기존 Linux 기기를 유지하고 Windows용 일반 기기를 추가합니다. 웹 편집 권한은 원래 Windows 프로필에 남습니다.
- 앱 이름과 아이콘을 CaveCodex Hub로 변경했습니다. 기존 설정 경로와 명령어는 유지합니다.

## 검증 범위

Windows에서 한국어·영어, 창 너비 5종, 화면 배율 100%·125%·150%·200%로 1,440개 배치와 갱신 중 클릭 400회를 검사했습니다. 메인 제어창에서 WebView2 모듈과 브라우저 하위 프로세스가 로드되지 않는 것도 확인했습니다.

공개 Alpha.7과 Linux 도구 및 서버 이미지가 동일하므로 기존 Pod를 다시 설치할 필요가 없습니다. 검증한 ZIP을 그대로 배포해 동봉 안내서에는 ‘로컬 시험판’으로 표기됩니다. Windows 실행 파일은 서명되지 않았습니다. Alpha.8은 로컬 시험판으로 제공했고 이 프리릴리스에 해당 변경 사항을 포함했습니다.

[시작 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.9/docs/CAVECODEX-HUB.ko.md) · [변경 기록](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.9/CHANGELOG.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.9/SHA256SUMS) · [소스 태그에 기록된 체크섬](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.9/release/v2.0.0-alpha.9/SHA256SUMS)
