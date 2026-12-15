# Alpha.7 제어창과 배포 파일 만들기

Alpha.7은 Alpha.6의 서버 이미지를 유지합니다. 사용자용 빠른 시작은 [설치 안내](QUICK-SETUP.ko.md), 시험 결과는 [검증 범위](QUICK-SETUP-VERIFICATION.ko.md)에서 확인할 수 있습니다.

1. [공개 Alpha.6](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/tag/v2.0.0-alpha.6)의 Windows 전체 ZIP을 입력 폴더에 준비합니다. Linux 도구는 Alpha.7에 포함된 `caveman-linux-x86_64.tar.gz`를 사용합니다. 두 파일의 고정 해시는 패키지 스크립트에서 검사합니다.
2. Codex 0.177.4의 [Windows x64](https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-win32-x64.tgz)와 [Linux x64](https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-linux-x64.tgz) 플랫폼 압축 파일을 입력 폴더의 `cli`에 원래 이름으로 둡니다.
3. Windows x64에서 현재 사용자 경로와 빌드 경로를 치환한 제어창을 빌드합니다. 아래 예시는 기본 Cargo 출력 위치를 사용합니다. Python 3.11 이상을 사용하고, 출력 폴더는 비어 있어야 합니다.

```powershell
$env:RUSTFLAGS = "--remap-path-prefix=$HOME=/build/user --remap-path-prefix=$PWD=/src"
cargo build --release --locked -p caveman-windows --bin ControlRoom
New-Item -ItemType Directory -Path .\out
python scripts/v2/package-quick-setup.py --base .\input\caveman-windows-x86_64.zip --linux .\input\caveman-linux-x86_64.tar.gz --cli .\input\cli --exe .\target\release\ControlRoom.exe --output .\out --release-dir .\out\assets
```

`out/assets`에는 Windows 전체 ZIP과 Alpha.6용 패치, Linux 도구, 서버 이미지, SHA256SUMS만 생성됩니다. 스크립트는 제어창에 포함된 소스와 해시, Linux 실행 파일, CLI 패키지, 라이선스 고지, 전체 ZIP과 패치의 일치 여부를 확인합니다. 직접 다시 빌드한 실행 파일의 해시는 컴파일러와 빌드 환경에 따라 달라질 수 있습니다.

## Alpha.6 기반 이미지와 공유 모델 검증

사용 안내는 [Personal 시작하기](PERSONAL.md)에 있다. 이 문서는 새 기기 그룹 API와 배포본을 다시 검증할 때 사용한다.

## 오프라인 이미지와 배포본 만들기

Windows 제어창은 Linux 압축 파일의 SHA-256과 서버 이미지의 SHA-256, 크기, 이미지 ID, 대시보드 파일의 해시를 비교한다. 빌드 순서에 따라 다음 바이너리에 앞 단계의 해시가 포함된다. 단계마다 생성된 파일을 같은 작업 트리에서 사용한다.

1. [Alpha.5 릴리스](https://github.com/CodeKi0303/caveman-opencodex-stack/releases/tag/v2.0.0-alpha.5)의 `server.oci.tar`, `caveman-linux-x86_64.tar.gz`, `caveman-windows-x86_64.zip`을 `base`에 둔다. 패키지 스크립트는 세 원본의 고정 해시를 확인한다. 별도의 새 출력 폴더를 사용한다.
2. Linux x86-64에서 Rust의 `x86_64-unknown-linux-musl` 표준 라이브러리와 musl-gcc로 게이트웨이를 빌드한다. 아래 명령의 작업 위치는 저장소 루트다. 여러 OS에서 작업한다면 단계별 소스 변경과 `build/linux` 디렉터리를 전달한다.
3. 서버 이미지 단계에서는 검증한 원본에서 OpenCodex·Caveman·Codex를 유지하고 새 게이트웨이, 감독 프로세스와 패키지 버전 정보를 추가한다. 새 이미지 ID가 cavectl의 정리 허용 목록과 Windows의 이미지 검사에 반영된다.

```bash
mkdir -p build/linux
cargo build --locked --release --target x86_64-unknown-linux-musl -p caveman-transport -p caveman-runtime
cp target/x86_64-unknown-linux-musl/release/caveman-gateway build/linux/
cp target/x86_64-unknown-linux-musl/release/caveman-supervisor build/linux/
python3 -B scripts/v2/package-personal-preview.py image --base base --linux build/linux --output build/release
cargo build --locked --release --target x86_64-unknown-linux-musl -p cavectl -p caveman-client
cp target/x86_64-unknown-linux-musl/release/cavectl build/linux/
cp target/x86_64-unknown-linux-musl/release/caveman-client build/linux/
python3 -B scripts/v2/package-personal-preview.py tools --base base --linux build/linux --output build/release
```

4. Windows x64에서 Visual Studio C++ 빌드 도구와 Rust MSVC를 사용한다. Python은 3.11 이상이 필요하다. 기본 Cargo 출력 경로를 바꾼 경우 `--windows`에 해당 release 디렉터리를 지정한다.

```powershell
cargo build --locked --release -p caveman-client -p caveman-windows
python.exe -B scripts/v2/package-personal-preview.py windows --base base --linux build/linux --output build/release
Get-FileHash -Algorithm SHA256 build/release/caveman-windows-x86_64.zip
```

결과는 `build/release`에 생성된다. 이미지 내용이 변경되는 후속 배포에서는 같은 태그를 다른 이미지 ID에 재사용하지 않는다. 기존에 받은 ZIP과 해시가 일치하는지 확인하려면 해당 ZIP을 만들 때 함께 생성된 SHA256SUMS를 사용한다.

## 단위 테스트

```text
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=1
```

실제 서버, 등록된 계정이나 네트워크 접근을 별도로 요구하는 테스트는 기본 실행에서 제외된다. 일괄적으로 무시 표시를 해제하지 않는다. Windows의 숨은 화면 테스트는 영어와 한국어, 여러 배율에서 버튼 폭과 컨트롤 겹침을 검사한다.

## 한 서비스에 두 개인 Pod 연결

시험 전용 rootless Podman 저장소에 검증한 이미지를 미리 올린다. Python 3, OpenSSL과 내부 bridge 네트워크를 지원하는 Podman이 필요하다.

```bash
podman load -i build/release/server.oci.tar
python3 tests/v2/shared_model_smoke.py --image localhost/caveman-stack:v2.0.0-alpha.6
```

스크립트는 외부 포트를 공개하지 않는다. 임시 네트워크 두 개를 각각 다른 개인 Pod에 연결하고 공용 시험 서비스만 양쪽에 연결한다. 같은 주소를 각각 다른 사설 주소로 해석해 HTTPS와 서로 다른 사용자 키를 시험한다. 이 구성은 운영에 필수인 네트워크 설정을 의미하지 않는다. 실제로 접근 가능한 OpenAI 호환 API가 있으면 그 주소를 그대로 사용한다.

한 Pod는 Chat Completions, 다른 Pod는 Responses 어댑터를 사용한다. 공급자 저장 전후 상태, 동일 이름 재등록 거부, 기기용 카탈로그 노출, Pod Codex의 최종 응답과 사용자별 요청 건수를 검사한다. 모델 API는 고정된 시험 동작을 수행하고 실제 모델 가중치나 계정은 사용하지 않는다. 생성한 임시 컨테이너와 네트워크는 테스트 종료 시 제거한다.

## 호환성 경계

- Pod의 원본 웹 편집 자격과 기기의 모델 호출 자격을 분리한다. 원격 자식 기기는 기기 그룹을 열람하거나 다른 기기 설정을 쓸 수 없다.
- 모델 기본값과 자동 동기화는 접속한 기기의 사용자 그룹으로 결정한다. 기기에서 사용자 ID를 지정할 수 없다. 저장 시 변경 번호를 비교해 오래된 화면의 덮어쓰기를 거부한다.
- 기기의 원본 설정과 응답은 서버에 올리지 않는다. 카탈로그 확인용 요약값은 모델 ID, 표시 여부, 컨텍스트, 추론 같은 동작 관련 항목에서 계산한다. 모델 목록에 없는 ID로 기본값을 바꾸지 않는다.
- `cavectl pod-tools`는 대상 인증서와 SSH 소유자를 확인한다. 연결 정보 입력은 표준입력만 사용한다. 저장된 모델 자격을 조회 결과에 포함하지 않는다. 동작 중인 Pod 외부에 별도 웹 서버를 열지 않는다.
