# Egoverse Launcher

에고버스 서버용 Windows 런처 · Tauri v2

## 개발

Windows, Node.js, pnpm 11.6.0, Rust/MSVC 빌드 도구, WebView2가 필요합니다.
모드팩 검증에는 JDK 25 이상이 필요합니다.

```powershell
pnpm install --frozen-lockfile
pnpm dev
```

- `pnpm dev:backend`: Rust 변경도 감시하며 실행.
- 개발 실행 전 버전과 로컬 앱 설정이 자동 동기화됩니다. 저장 경로는 `EGOVERSE_STORAGE_ROOT`로 재정의할 수 있습니다.

## 검증·빌드

```powershell
pnpm lint
pnpm test
pnpm format:check
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm build
```

## 주요 설정

| 위치 | 내용 |
| --- | --- |
| `config/app.config.json` | OAuth, 배포 저장소, 접속 서버, 공지 API |
| `config/server.manifest.json`, `config/client.config.json` | 서버·클라이언트 기본값 |
| `config/distribution*.json`, `config/*artifacts.lock.json` | 배포 목록, 공개키, 버전·해시 |
| `src-tauri/tauri.conf.json`, `src-tauri/src/types.rs`, `.github/scripts/sync-local-app-config.mjs` | 앱 식별자·저장 경로 |
| `src/landing.html` | 창 제목·로딩 화면 이름 |
| [`workers/discord-notices/README.md`](workers/discord-notices/README.md) | 공지 Worker 설정·연결 |

## 개발 시 주의

- `src/vendor/tauri`는 실행에 필요한 소스입니다. 삭제하지 않습니다.
- `config/fabric-profile.snapshot.json`은 Rust 빌드 입력입니다. 원문 바이트를 보존하고 잠금파일과 함께 갱신합니다.
- 번들 설정은 최초 기본값입니다. 기존 사용자 설정을 매 실행마다 덮어쓰지 않습니다.
- 공통 글꼴은 `src/assets/fonts`의 사본과 라이선스를 유지합니다. 앱 아이콘은 `src-tauri/icons/icon.ico`를 사용합니다.
- 개인키·토큰·로컬 설정·빌드 산출물은 커밋하지 않습니다. 인증 변경 시 PKCE, 로그 비밀정보 제거, DPAPI 복구, URL allowlist를 검토합니다.

## Kokonut Client 업데이트 확인

모드팩 변경·배포 전 [GitHub 릴리스](https://github.com/onestarluv/kokonut_client/releases)를 확인합니다. `1.1.0`에 고정하거나 Modrinth에 없다는 이유로 제외하지 않습니다.

1. Minecraft/Fabric 호환 버전으로 `.files/mods`의 JAR을 교체하고 중복 버전을 제거합니다.
2. `config/distribution.sources.json`, `config/distribution.json`의 버전·크기·해시와 변경 기록을 갱신합니다. GitHub 모드는 출처 검증·빌드 지원과 최종 `mods.zip` 포함 여부도 확인합니다.
3. `pnpm distribution:verify:mods`, `pnpm distribution:build`를 실행하고 실제 게임 로딩·서버 접속을 별도로 확인합니다.
4. 배포 manifest를 다시 서명합니다. 서명 후 JSON 바이트를 바꾸지 않습니다. 키는 `%APPDATA%/egoverse-launcher/secrets`에 보관합니다.

확인 날짜·태그·파일명·해시를 기록하며, GitHub 조회 실패 시 최신 여부 미확인으로 남깁니다.
