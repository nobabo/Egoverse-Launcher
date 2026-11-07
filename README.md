# Egoverse Launcher

에고버스 서버를 위한 Windows Tauri v2 런처입니다. Microsoft 로그인, Java 25 설치,
Minecraft 26.3/Fabric 설치와 실행, 배포 서명 검증과 공지 연동을 지원합니다.

## 개발

Node.js, pnpm 11.6.0, Windows Rust/MSVC 도구와 WebView2가 필요합니다.

```powershell
pnpm install --frozen-lockfile
pnpm dev
```

프런트엔드 변경을 적용하려면 `pnpm dev`, Rust 백엔드 변경도 감시하려면 `pnpm dev:backend`를 사용합니다.
개발 실행의 사전 단계는 버전을 동기화하고 에고버스 로컬 앱 설정을 갱신합니다.

## 검증과 빌드

```powershell
pnpm lint
pnpm test
pnpm format:check
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm distribution:verify:mods
pnpm build
```

메인 화면, 로딩 화면, 환경설정과 알림창은 흑백 테마를 사용합니다.
‘플레이’를 누르면 같은 화면에서 준비 상태를 표시하고 Minecraft Quick Play로 서버에 접속합니다.
최초 계정 연결도 ‘플레이’에서 시작합니다.

SVG와 `src/vendor/tauri`의 JavaScript bridge는 실행에 필요합니다.
로고는 `../assets/ego.psd`의 표시 중인 픽셀 얼굴에서 눈·입·볼의 경계를 추출하고, 바깥 윤곽을 정사각형으로 단순화한 SVG입니다.
`src/assets/egoverse-emblem.svg`는 메인·시작 화면의 은백색 외곽선, 이중 윤곽과 궤도를,
`src/assets/egoverse-logo.svg`는 밝은 상단 바의 검은 외곽선을 제공합니다.
앱·설치 프로그램 아이콘은 `src/assets/egoverse-app-icon.svg`에서 생성한 `src-tauri/icons/icon.ico`를 사용하며,
`src-tauri/tauri.conf.json`의 `bundle.icon`에서 지정합니다. 빌드 시 임시 아이콘으로 덮어쓰지 않습니다.
작업 표시줄에서 잘 보이도록 앱 아이콘은 밝은 배경과 굵은 검은 윤곽선을 사용합니다.
아이콘 원본을 수정했다면 다음 명령으로 Windows 아이콘을 다시 생성합니다.

```powershell
pnpm exec tauri icon src/assets/egoverse-app-icon.svg --output .tmp/egoverse-brand-icons
Copy-Item -LiteralPath .tmp/egoverse-brand-icons/icon.ico -Destination src-tauri/icons/icon.ico
```

런처 글꼴 원본은 `.files/fonts/galmuri11.ttf`, `.files/fonts/galmuri11_bold.ttf`입니다.
실행·배포용 사본은 `src/assets/fonts`에 포함하며, 일반(400)·굵게(700)를 공통 `Egoverse UI` 글꼴로 사용합니다.
화면 전체의 글꼴은 `src/styles/base/base.css`에서 설정합니다. 라이선스는 `src/assets/fonts/OFL.txt`에 있습니다.

## 운영 환경

- Minecraft: `26.3`, Fabric Loader: `0.20.1`, Java: `25`.
- 서버: `map.gomsv.kr:20002`.
- 저장소·배포: [nobabo/Egoverse-Launcher](https://github.com/nobabo/Egoverse-Launcher). 런처 소스와 공개 릴리스 파일을 제공합니다.
- 공지: [에고버스 공지 API](https://egoverse-notices.yjh802637.workers.dev/notices).
- 앱 식별자: `com.nobabo.egoverselauncher`.
- 데이터: `%APPDATA%/egoverse-launcher`.
- WebView: `%LOCALAPPDATA%/egoverse`.
- OAuth 임시 WebView: `%LOCALAPPDATA%/egoverse-oauth`.

계정과 게임 데이터는 에고버스 전용 경로를 사용합니다.
Microsoft OAuth Client ID는 기존 공개 클라이언트 설정을 유지합니다. 운영 설정 위치는 다음과 같습니다.

- `config/app.config.json`: OAuth, 배포 저장소, 서버 자동 접속과 공지 API.
- `config/server.manifest.json`, `config/client.config.json`: 서버와 클라이언트의 seed 기본값.
- `config/distribution*.json`, `config/*artifacts.lock.json`: 배포 목록, 공개키와 파일 해시.
- `config/fabric-profile.snapshot.json`: Rust가 직접 포함하는 Fabric 원문. 잠금파일과 함께 갱신하며 포맷을 바꾸지 않습니다.
- `src-tauri/tauri.conf.json`, `src-tauri/src/types.rs`, `.github/scripts/sync-local-app-config.mjs`: 앱 식별자와 저장 경로. 개발 동기화 경로는 `EGOVERSE_STORAGE_ROOT`로 재정의합니다.
- `src/landing.html`: 창 제목과 로딩 화면 이름. 메인 이름은 서버 manifest의 `name`입니다.
- `workers/discord-notices/wrangler.toml`: 공지 Worker. 현재 기본 공지 모드이며, 추후 연결할 서버 `1510900749381406891`과 공지 채널 `1529193897149075718`을 저장했습니다. 봇 연결 절차는 해당 폴더의 README에 있습니다.

## 26.3 모드팩

기존 모드 75개 중 70개를 26.3 호환 버전으로 갱신하고, JEI의 필수 의존성 `mezzconfig` 1개를 추가했습니다.
미지원 모드 5개(낙엽, 명령어 소문자 강제, 한글 채팅 패치, 지도 툴팁, Sodium Core Shader Support)는 제외했습니다.
전체 변경 기록과 원본 링크는 `config/modpack-upgrade-report.json`에 있습니다.

`config/modpack.projects.json`은 확인 대상 프로젝트 목록입니다.
`config/distribution.sources.json`에는 선택한 Modrinth 프로젝트/버전 ID, 26.3/Fabric 지원 정보,
공식 URL, 크기와 SHA-256/SHA-512를 고정합니다. 이전 모드 설정과 셰이더 프리셋은 새 배포에 포함하지 않습니다.
기존 클라이언트 설정은 실행할 때마다 덮어쓰지 않습니다.

실제 관리할 모드 JAR은 프로젝트 루트의 `.files/mods`에 보관합니다.
검증과 빌드는 이 폴더를 사용하며 누락된 파일만 고정된 공식 URL에서 받습니다.
모드를 바꿀 때는 소스 목록과 배포 해시도 함께 갱신합니다.

```powershell
pnpm distribution:verify:mods
pnpm distribution:build
```

모드 검증은 JDK 25 이상이 필요합니다. 원본 JAR과 포함된 JAR의 필수 의존성과 충돌 조건을
Fabric 자체 버전 판정기로 검사합니다. 게임 실제 로딩과 서버 접속은 별도로 확인해야 합니다.
빌드는 `.tmp` 아래 새 폴더에 결정적인 ZIP을 만들고 배포 목록의 해시와 대조합니다.
핀을 바꾼 뒤에는 `pnpm distribution:build .tmp/<새-폴더> --write`로 배포 목록을 갱신합니다.

### ToadLib 초기화 충돌 수정

`1.0.2`는 ToadLib을 공식 `1.5.2-26.3-fabric`으로 고정합니다.
`1.5.3` JAR에는 설정 로딩에 사용하는 JSON5 라이브러리가 포함되지 않아
`NoClassDefFoundError: de/marhali/json5/Json5Element`로 게임이 종료됩니다.
선택한 버전은 JSON5 대신 Minecraft에 포함된 Gson을 사용하며, 26.3/Fabric 모드팩의
의존성 검사와 실제 게임 메인 메뉴 로딩을 확인했습니다. 서버 접속은 별도 검증 대상입니다.
출처와 SHA-256/SHA-512는 `config/distribution.sources.json`, 교체 사유는
`config/modpack-upgrade-report.json`에 기록합니다.

비정상 종료 시 런처는 이번 실행에서 생성된 `crash-reports/crash-*-client.txt`의
예외 원인과 경로를 표시하고, 토큰을 제거한 보고서를 프로세스 로그에도 기록합니다.
`javaw.exe`의 출력에 오류가 남지 않는 경우에도 충돌 보고서로 원인을 확인할 수 있습니다.

### Kokonut Client 업데이트 확인

`kokonut-client`는 담당자가 GitHub에서 계속 업데이트하는 자체 모드입니다.
현재 로컬 기준 파일은 `.files/mods/kokonut-client-1.1.0.jar`이며, `1.1.0`을 최신 버전으로 고정하지 않습니다.
모드팩 갱신과 배포 준비 때마다 [GitHub 릴리스](https://github.com/onestarluv/kokonut_client/releases)의 새 버전을 확인하고,
Minecraft 26.3/Fabric과 호환되는 업데이트가 있으면 적용하세요.
이 주소는 현재 JAR의 내장 업데이터가 사용하는 `onestarluv/kokonut_client` 저장소를 기준으로 합니다.

1. 릴리스 버전·게시일·JAR 자산과 담당자의 변경 내용을 확인합니다.
2. 호환되는 새 JAR로 `.files/mods`의 기존 파일을 교체하고 같은 모드 ID(`kokonut_client`)의 구버전이 중복되지 않게 정리합니다.
3. 배포 입력, `config/distribution.sources.json`, `config/distribution.json`의 모드 목록·크기·해시와 변경 기록을 함께 갱신하고, 모드가 최종 `mods.zip`에도 포함되는지 확인합니다. 현재 원격 모드 빌드·검증 경로는 Modrinth 전용이므로 GitHub 모드는 그에 맞는 출처 검증과 빌드 지원을 먼저 갖춰야 합니다. Modrinth에 없다는 이유로 제외하지 않습니다.
4. 의존성·무결성과 실제 게임 로딩을 검증하고, 배포 manifest를 다시 서명합니다. 확인 날짜·적용한 태그·파일명·해시를 기록합니다.

GitHub 조회가 실패하거나 404가 나오면 최신 여부를 확인하지 못한 것으로 기록하고 저장소 주소와 접근 권한을 확인합니다.
모드 자체의 자동 업데이트가 있더라도 런처의 배포 목록과 고정 해시 갱신까지 확인해야 합니다.

확인 기록(2026-11-07): JAR 내부에서 위 저장소의 `/releases/latest` 조회 주소를 확인했습니다.
현재 저장소·최신 릴리스 조회는 404를 반환해 최신 여부를 확인하지 못했으며, 로컬 `1.1.0`은 그대로 유지했습니다.

## 배포 서명

서명 도메인은 `egoverse-distribution-v2`이며 공개키는 `config/distribution.public-keys.json`에 있습니다.
개인키는 `%APPDATA%/egoverse-launcher/secrets/distribution-signing-key.json`에 Windows DPAPI로 암호화해 보관합니다.

```powershell
node .github/scripts/sign-distribution.mjs config/distribution.json .tmp/distribution.json.sig
node .github/scripts/verify-signed-distribution.mjs config/distribution.json .tmp/distribution.json.sig
```

CI에서는 `DISTRIBUTION_ED25519_KEY_ID`, `DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64`를 사용합니다.
서명은 JSON 원문 바이트를 대상으로 하므로 서명 후 manifest의 포맷을 바꾸지 않습니다.
새 릴리스는 모든 파일을 초안에 올린 뒤 게시하며, GitHub의 immutable release 설정을 사용합니다.
