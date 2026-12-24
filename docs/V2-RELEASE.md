# CaveCodex Hub v2.0.0-alpha.13 · 여러 로컬 모델과 기기 연결

같은 모델 서버에서 서로 다른 모델 ID를 차례로 등록할 수 있습니다. 기기 연결과 Codex CLI 설치 결과를 구분하고, 스크롤 후 버튼 글자가 겹치거나 일부 사라지는 문제를 수정했습니다.

## 다운로드

| 사용 환경 | 받을 파일 |
| --- | --- |
| Alpha.12 전체 폴더가 있음 | [Windows x64 패치 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.13/caveman-windows-alpha12-patch.zip) |
| 처음 설치하거나 다른 버전에서 업데이트 | [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.13/caveman-windows-x86_64.zip) |
| Linux에 직접 설치 | [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.13/caveman-linux-x86_64.tar.gz) · [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.13/server.oci.tar) |

진행 중인 작업을 마친 뒤 제어창과 트레이의 브리지를 종료하세요. 패치는 **Alpha.12 전체 폴더의 복사본**에 모두 덮어씁니다. 전체 ZIP은 새 폴더에 풉니다. Windows 실행 파일에는 코드 서명이 없습니다.

## 기존 Pod에서 사용하기

1. 새 폴더의 **CaveCodex Hub.exe**를 열고 기존 Pod를 설치한 SSH 계정으로 연결합니다. **Pod 구성 및 업데이트**에서 **도구 갱신…**이 표시되면 먼저 서버 관리 도구를 갱신합니다. 기존 Pod와 서버 이미지는 그대로 사용할 수 있습니다.
2. **공유 로컬 모델 연결**에서 API 주소와 필요한 키를 넣고 서버가 제공하는 모델 ID 한 개를 입력합니다. 첫 모델을 연결한 뒤 같은 주소에 다른 ID를 입력해 다시 연결합니다. 예전 `caveman-local/모델ID` 연결은 유지됩니다.
3. 기기를 동기화하고 연결 결과에 표시된 **전체 모델 ID**를 선택하세요. 예를 들어 `lab-code`를 등록하면 `caveman-local-lab-code/lab-code`처럼 표시됩니다. 이름이 겹치면 구분 문자가 붙을 수 있습니다.
4. 기기 추가가 중단됐던 경우 **기기 추가**에서 같은 기기로 다시 연결합니다. 이미 설치한 Codex CLI를 유지하고, CLI를 사용할 수 없어도 브리지와 설정을 적용할 수 있습니다. CLI 설치가 필요한 경우 **기기 설정**에서 다시 시도하세요.

## 적용 범위

- 제어창 본문과 사이드바에서 위아래로 스크롤할 때 이동한 버튼과 입력란을 다시 그립니다.
- 설치된 CLI를 바꾸거나 Pod의 모델 계정으로 로그인할 필요 없이 기기를 설정할 수 있습니다. CLI 로그인과 실제 요청 검사에는 실행 가능한 CLI가 필요합니다.
- 기기 접근 권한과 Pod 연결 검사는 유지됩니다. WSL과 원격 Linux에서는 대상 사용자의 systemd 세션과 Python 3.11 이상이 필요합니다.

[공유 모델 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.13/docs/PERSONAL.md) · [기기 연결 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.13/docs/QUICK-SETUP.ko.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.13/SHA256SUMS)
