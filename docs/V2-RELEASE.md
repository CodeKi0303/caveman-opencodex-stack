# Caveman v2.0.0-alpha.6 프리릴리스

## 설치 파일

Windows에서는 [Windows x64 전체 ZIP](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.6/caveman-windows-x86_64.zip) 하나를 받으세요. 제어창, 브리지, 원본 OpenCodex 대시보드, Linux 설치 도구와 서버 이미지를 포함합니다. 이번 버전은 Linux 구성도 함께 바뀌어 Windows 전용 패치를 따로 제공하지 않습니다.

Linux에서 직접 설치할 때는 [Linux x86-64 도구](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.6/caveman-linux-x86_64.tar.gz)와 [서버 OCI 이미지](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.6/server.oci.tar)를 받으세요. 이미지 태그는 `localhost/caveman-stack:v2.0.0-alpha.6`입니다.

## 달라진 점

- **내 기기와 내 서버**로 화면을 정리했습니다. SSH로 개인 Pod를 준비하고 연결 검사 후 **이 PC 바로 연결**로 첫 기기를 등록할 수 있습니다.
- **Pod 구성·업데이트**에서 OpenCodex, Caveman과 Codex CLI 버전 및 로그인 상태를 확인하고 Pod의 Codex 기기 코드 로그인을 시작할 수 있습니다.
- **공유 로컬 모델 연결**에서 Windows나 Linux에 있는 OpenAI 호환 API를 등록할 수 있습니다. 각 개인 Pod에 같은 주소와 본인의 키를 입력하세요. Chat Completions와 Responses를 지원하며, Codex는 내장 `openai` 공급자를 유지합니다.
- **모델 및 동기화**에서 내 기본 모델을 고르고 등록한 기기의 반영 상태를 확인할 수 있습니다. 원본 OpenCodex에서 바뀐 모델 사용 여부, 컨텍스트와 추론 설정을 반영합니다.
- Windows, WSL, 원격 Linux와 Pod에서 Codex 응답을 별도로 검사합니다. 실제 요청은 사용량이나 비용을 발생시킬 수 있습니다.

## 기존 사용자의 업데이트 순서

1. 진행 중인 요청을 마치고 기존 제어창과 트레이 브리지를 종료합니다. 새 ZIP 전체를 빈 폴더에 풀고 `ControlRoom.exe`를 엽니다.
2. **SSH로 준비 → 내 Pod**에서 기존 Pod를 선택합니다. 이전 도구로 표시되면 **Pod 구성·업데이트 → 도구 갱신**을 진행합니다.
3. **구성 업데이트 및 복구 → 업데이트**에서 동봉 이미지를 적용합니다. 백업 후 해당 Pod가 재시작되므로 함께 사용하는 기기에 잠시 연결 중단이 생길 수 있습니다.
4. 원격 기기는 **원격 PC → 설치 및 연결**에서 기존 등록을 유지하며 연결 도구를 갱신합니다. **모델 및 동기화**에서 설정을 확인하고 새 Codex 세션으로 검사합니다.

## 확인할 사항

공유 모델과 기기별 동기화 기능은 격리된 시험 환경에서 실제 Codex CLI와 모의 OpenAI 호환 API를 사용해 검증했습니다. 실제 계정 OAuth 승인이나 사용 환경별 모델 성능은 별도로 확인하세요. Windows 실행 파일은 프로젝트 코드 서명이 없는 시험판입니다.

[시작 안내](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.6/docs/PERSONAL.md) · [검증 범위](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.6/docs/PERSONAL-VERIFICATION.md) · [변경 기록](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.6/CHANGELOG.md) · [SHA256SUMS](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/download/v2.0.0-alpha.6/SHA256SUMS)

## 무결성 확인

Windows에서 내려받은 파일의 SHA-256이 SHA256SUMS의 해당 줄과 일치하는지 확인하세요.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\caveman-windows-x86_64.zip
```

Linux에서 세 배포 파일과 SHA256SUMS를 같은 폴더에 내려받았다면 다음 명령으로 검증할 수 있습니다.

```sh
sha256sum --check SHA256SUMS
```

[소스 태그에 포함된 해시](https://github.com/CodeKi0303/caveman-opencodex-stack/blob/v2.0.0-alpha.6/release/v2.0.0-alpha.6/SHA256SUMS)와도 대조할 수 있습니다. 이번 프리릴리스는 기존 정식 릴리스와 GHCR 배포 채널을 변경하지 않습니다.
