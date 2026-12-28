# Egoverse Launcher

에고버스 서버용 Windows 런처 · Tauri v2

[임시 파일 관리](docs/README.md) · [모드팩 배포 이력](docs/releases.md) · [시작 시간 측정 결과](docs/startup-2026-12.md)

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

## 실행 성능

- Java 25의 G1 설정에 압축 객체 헤더와 초기 메타스페이스 GC 임계값 192 MiB를 적용합니다. 사용자가 선택한 최대 메모리는 유지합니다.
- 클라이언트 설정 3에서는 렌더 거리를 12청크, 시뮬레이션 거리를 8청크로 줄였습니다. 구름·날씨 표시 거리와 생물 군계 혼합 범위를 줄이고 입자 수를 낮추며 엔티티 그림자를 끕니다. 기존 설정 파일과 게임 내 값이 모두 이전 기본값과 일치하는 항목만 한 번 바꿉니다. 이후 게임에서 조정한 값과 셰이더 선택은 유지합니다.
- 새 프로필에는 첫 실행 전에 `config/chattytimestamps.toml`을 만듭니다. ChattyTimestamps 1.1.4가 첫 시스템 메시지를 처리하다가 연결이 끊기는 문제를 방지합니다. 기존 파일은 그대로 둡니다.
- 시작 구간별 시간은 저장 폴더의 `logs/minecraft-process-*.log`에서 확인합니다. `Spawned Java process`, `Game window detected`, `First multiplayer connection attempt`, `First advancement sync`는 플레이 요청부터 각각 Java 실행, 창 감지, 첫 접속 시도, 첫 발전 과제 동기화까지 걸린 시간입니다. 발전 과제 동기화 시점은 첫 화면이 그려지는 시점과 다를 수 있습니다.

2026-12-13에 26.3/Fabric 배포 후보에 [ModernFix-mVUS](https://modrinth.com/mod/modernfix-mvus/version/SNAb2xVu)를 선택 모드로 추가했습니다. Lithium과 중복되는 생물 군계 온도 최적화는 새 설정에서 끕니다. 초기화 중 JSON5 클래스가 없어 충돌하는 ToadLib 1.5.3은 [1.5.2](https://modrinth.com/mod/toadlib/version/vgv1SzFq)로 되돌렸습니다. Drip Sounds는 0.6.4 안정판으로 바꾸고 Visuality 0.7.15는 동일 파일의 안정판 정보를 반영했습니다. 이 Minecraft 버전에 맞는 안정판이 없는 네 모드는 `config/modpack-upgrade-report.json`에 기존 핀을 기록했습니다.

## 개발 시 주의

- `src/vendor/tauri`는 실행에 필요한 소스입니다. 삭제하지 않습니다.
- `config/fabric-profile.snapshot.json`은 Rust 빌드 입력입니다. 원문 바이트를 보존하고 잠금파일과 함께 갱신합니다.
- 기존 사용자 설정과 게임 옵션은 유지합니다. 로컬 `app.config.json`과 `server.manifest.json`에서는 각각 표시 이름인 `productName`과 `name`만 읽어 적용합니다. 로그인 주소, 서버, 실행 인자와 작업 경로는 빌드에 포함된 설정에서 변경합니다.
- 게임 저장 위치는 로컬 드라이브 아래의 일반 폴더로 지정합니다. 공유 경로, 장치 경로, 링크와 정션을 사용할 수 없습니다. 클라이언트 실행에는 서명된 Fabric 잠금 목록이 필요합니다. 실행 클래스와 인자는 해시를 확인한 Minecraft 및 Fabric 메타데이터에서 구성합니다.
- 최대 메모리는 설정 화면에서 조절합니다. 추가 JVM 인자는 `-Xms`, `-Xss`와 일부 메모리·G1 옵션만 허용합니다. 전체 목록은 `src-tauri/src/commands.rs`의 `allowed_jvm_arg`에 있습니다. 게임 인자는 `--fullscreen`, `--disableMultiplayer`, `--disableChat`만 허용합니다. 이전에 저장한 인자가 거부되면 설정에서 해당 항목을 삭제하고 저장합니다.
- 공통 글꼴은 `src/assets/fonts`의 사본과 라이선스를 유지합니다. 서버 팩과 같은 파일이며, 게임처럼 또렷하게 보이도록 글자 크기는 10px의 배수를 기본으로 하고 설정·모드·공지·알림창의 굵은 항목 제목에만 15px을 사용합니다(`src/styles/base/base.css`의 `--font-small`·`--font-text`·`--font-title`). 앱 아이콘은 `src-tauri/icons/icon.ico`를 사용합니다.
- 설치 파일의 아이콘·그림·문구는 `src-tauri/installer`에 있습니다. `Korean.nsh`에는 tauri-bundler의 같은 파일에 있는 키를 모두 유지하고, Tauri가 BOM을 붙이므로 BOM 없는 UTF-8로 저장합니다. `hooks.nsh`는 BOM이 있는 UTF-8로 저장합니다. `productName`과 게시자(`identifier`)는 기존 설치를 찾는 데 쓰이므로 바꾸지 않습니다.
- 개인키·토큰·로컬 설정·빌드 산출물은 커밋하지 않습니다. 인증 변경 시 PKCE, 로그 비밀정보 제거, DPAPI 복구, URL allowlist를 검토합니다.

## 모드 관리와 필수 모드 지정

메인 화면의 **모드**에서 설치된 JAR의 이름·버전·활성화 상태를 확인하고 검색할 수 있습니다. 선택 모드는 파일을 `이름.jar` ↔ `이름.jar.disabled`로 바꿔 켜고 끕니다. 추가한 모드와 선택 상태는 게임 파일 복구·업데이트 때도 유지되며, 게임 실행·준비 중에는 전환할 수 없습니다.

목록은 JAR의 `fabric.mod.json`에서 개발자와 아이콘을 읽어 이름·버전과 함께 표시합니다. 아이콘 파일이나 개발자 정보가 없으면 기본 아이콘·`개발자 정보 없음`으로 표시합니다. 모드 정보 영역을 누르면 서명된 배포 목록에 지정된 Modrinth/GitHub 원본 페이지를 기본 브라우저로 엽니다. 활성화 스위치는 별도로 동작합니다. 파일명은 화면의 개발자 표시를 대신하지 않으며 검색에만 계속 사용할 수 있습니다.

JAR 자체에 정보가 부족한 경우 관리자 소스인 `config/mod-display.json`에서 모드 ID별 표시 정보를 보완합니다. Kokonut은 제공받은 원본 이미지 `src/assets/kokonut-mod.jpg`와 개발자 `Ping_Pong`을 사용합니다. 이 정보는 앱에 내장되며 원본 JAR이나 필수 정책을 수정하지 않습니다. EMF·ETF의 설명에 포함된 비표준 줄바꿈도 읽어 `Traben`과 JAR 내 아이콘을 표시합니다.

**모드 폴더 열기**는 현재 게임 프로필의 `mods` 폴더를 엽니다. **모드린스에서 찾기**는 현재 Minecraft 버전과 Fabric을 선택한 검색 창을 엽니다. 설치할 때마다 파일 이름과 출처를 확인하고 승인하세요. JAR은 게임에서 코드를 실행할 수 있습니다. 파일당 최대 128 MiB, 동시에 최대 두 건을 처리합니다. 모드는 `mods`, 셰이더는 `shaderpacks`, 리소스팩은 `resourcepacks`에 추가합니다. 게임 실행 중에는 종료 후 반영합니다.

필수 여부는 **관리자 배포 설정**인 `config/distribution.sources.json`의 각 모드 항목에 `required`로 지정합니다.

```json
{
  "targetPath": "mods/example.jar",
  "required": false
}
```

위 예시는 기존 모드 항목에 추가할 필드이며, 나머지 출처·버전·해시 필드는 유지합니다. `true`는 비활성화 불가, `false`는 사용자 전환 허용입니다. 생략하면 기존 정책과 같이 필수입니다. 현재 배포 설정은 Kokonut Client만 `required: true`이며, 나머지 모드는 모두 `false`입니다. Kokonut Client의 의존 모드인 Fabric API도 사용자 전환이 가능하므로, 비활성화하면 의존성 오류로 게임이 실행되지 않을 수 있습니다.

변경 후 `pnpm distribution:build --write`로 배포 manifest를 갱신하고 검증·재서명하여 새 배포로 내보냅니다. `distribution:sync:modpack`도 이 값을 보존합니다. **필수 모드 지정은 사용자 설정이나 IPC로 변경할 수 없으며, 백엔드는 서명 검증을 통과한 배포 목록만 사용합니다.** 사용자가 폴더에서 필수 파일을 끄거나 삭제해도 다음 게임 실행에서 검증·복구합니다. 배포 모드의 버전이 바뀌어도 Fabric 모드 ID가 같으면 선택 모드의 비활성화 설정을 이어받습니다.

런처는 `config/distribution.json`과 공개 서명 `config/distribution.json.sig`를 함께 내장합니다. 내장 목록의 시퀀스와 이전에 적용한 시퀀스 중 큰 값이 하한입니다. 새 설치나 캐시 삭제 후에도 내장 목록보다 오래된 배포를 사용하지 않습니다. 더 높은 시퀀스의 검증된 캐시가 있으면 그 목록을 사용합니다. `config/distribution.sources.json`에서 `sourceType`이 `bundled`인 파일은 Rust 빌드에 포함됩니다.

## 배포 목록 갱신과 서명

1. `config/distribution.sources.json`과 `config/distribution.json`의 `releaseTag`와 `sequence`를 함께 올립니다. Java만 갱신한 배포 1.0.13(시퀀스 19)은 Temurin 25.0.5.1+2를 사용하고 `archiveTag`와 `channels.stable.version`은 기존 압축 파일의 태그 1.0.12를 유지합니다. 압축 파일을 변경할 때는 `archiveTag`를 제거하고 콘텐츠 버전을 새 태그에 맞춥니다.
2. 변경한 항목에 따라 `pnpm distribution:lock:runtime` 또는 `pnpm distribution:lock:minecraft`로 잠금 파일을 갱신합니다. `pnpm distribution:build`, `pnpm distribution:verify:runtime`, `pnpm distribution:verify:mods`로 검증합니다.
3. 승인된 별도 서명 환경에서만 `DISTRIBUTION_ED25519_KEY_ID`와 `DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64`를 서명 프로세스에 주입합니다. `node .github/scripts/sign-distribution.mjs config/distribution.json <새 서명 파일 경로>`를 실행합니다. 기존 로컬 DPAPI 키 파일은 자동으로 읽거나 삭제하지 않습니다. 운영자는 복구 가능 여부를 확인한 뒤 기존 키를 격리하거나 교체합니다.
4. `node .github/scripts/verify-signed-distribution.mjs config/distribution.json <새 서명 파일 경로> <예상 태그>`로 검증한 서명을 `config/distribution.json.sig`에 반영합니다. `pnpm distribution:verify:signature`는 이 파일과 추적 중인 소스의 태그 및 시퀀스를 대조합니다. 태그 기반 CI에서는 GitHub 태그도 일치해야 합니다. 서명 후 JSON 바이트를 바꾸지 않습니다.

## 광산 Jade 연동

[Jade 26.3.5](https://modrinth.com/mod/jade/version/71CTWqdE)는 선택 모드입니다. 광산 블록 이름은 흰색으로, 그 아래 출처는 파란색 `Egoverse`로 표시합니다. 연동 기능은 Kokonut Client에 포함되어 있으니 예전 별도 `kokonut-mine-jade` JAR은 mods 폴더에서 빼 주세요. Jade를 꺼도 광산 소리블록의 깜빡임 방지는 동작합니다.

서버의 Kokonut_Mine이 접속과 Nexo 갱신 때 `kokonut:mine_jade` 채널로 블록 상태, ID, 모델, 표시 이름을 보냅니다. 클라이언트는 정확히 일치하는 상태에만 정보를 표시하고 접속 종료 시 목록을 비웁니다. 광산의 줄 위치는 전송하지 않습니다. 아이콘에는 서버 리소스팩이 필요합니다.

2026-12-15에 최신 태그 `v1.1.0`을 확인하고 [PR #1 커밋 5285929](https://github.com/onestarluv/kokonut_client/commit/52859295e6091609a5d9c51a6bf76ef144f665bc)를 빌드했습니다. 1.0.6(sequence 11)에 포함한 `kokonut-client-1.1.0.jar`의 SHA-256은 `f8edc73a41a64ba6a1ee40816c25c78aca68a2d2c95d3ab79a1b7bd81f53544d`입니다. 모드 74개 중 코코넛 클라이언트 외 26개를 안정판으로 업데이트했습니다.

## Kokonut Client 업데이트 확인

모드팩 업데이트 시 모든 Modrinth 모드는 **안정판(`release`) 버전만** 적용합니다(`beta`/`alpha` 버전은 다운로드하지 않으며, 해당 Minecraft 버전의 안정판이 아직 없는 기존 모드는 현재 핀 버전을 유지합니다).

모드팩 변경·배포 전 [GitHub 릴리스](https://github.com/onestarluv/kokonut_client/releases)를 확인합니다. `1.1.0`에 고정하거나 Modrinth에 없다는 이유로 제외하지 않습니다.

1. Minecraft/Fabric 호환 버전으로 JAR을 교체하고 중복 버전을 제거합니다. Modrinth 모드는 `.files/mods`, Kokonut Client는 `config/mods`의 원본과 아래 소스 설정을 함께 갱신합니다.
2. `config/distribution.sources.json`, `config/distribution.json`의 버전·크기·해시와 변경 기록을 갱신합니다. GitHub 모드는 출처 검증·빌드 지원과 최종 `mods.zip` 포함 여부도 확인합니다.
3. `pnpm distribution:verify:mods`, `pnpm distribution:build`를 실행하고 실제 게임 로딩·서버 접속을 별도로 확인합니다.
4. 위의 **배포 목록 갱신과 서명** 절차로 다시 서명하고 검증합니다.

확인 날짜·태그·파일명·해시를 기록하며, GitHub 조회 실패 시 최신 여부 미확인으로 남깁니다.

2026-11-08 확인: `onestarluv/Kokonut`은 비공개 저장소이며 GitHub 인증 조회 시 릴리스가 없습니다. 제공받은 `kokonut-client-1.1.0.jar`(Fabric 모드 ID `kokonut_client`, Minecraft 26.3)를 원본 그대로 `config/mods`에 포함했습니다. SHA-256은 `7930c06486163cffd0add57a77f741ab9b776c36e1aad8184269221fdf96730a`입니다. 원본에 `pack.mcmeta`는 없으며 실제 게임 로딩은 아직 검증하지 않았습니다.

2026-12-01 확인: `onestarluv/kokonut_client` 저장소에서 `v1.1.0` 릴리스(`2026-11-02`)보다 최신인 `main` 커밋 `6a553d7`(`2026-11-25`)을 확인·빌드(`gradlew check build` 통과)하여 `config/mods/kokonut-client-1.1.0.jar`(144,296B, SHA-256 `62e89e892f0d6031d9cea514be2f7ec11d65d6cd71fe0537df7bc5f362349002`)로 교체하고 배포 manifest(`1.0.5`, `sequence: 6`)를 재서명했습니다.

2026-12-24 확인: 최신 릴리스는 `v1.2.2`이고 `main` 커밋 `1e8a803`이 1.2.3입니다. 1.2.3에 로컬 수정인 승강기 스크롤과 자동 재접속을 합쳐 빌드한 `kokonut-client-1.2.3.jar`(SHA-256 `ed841357bed5d9bf2bb5ce968eab1faa3a73d8174daee199ef3e0b7f0b65b596`)를 1.0.8(sequence 14)에 포함했습니다. 원본 1.2.3으로 교체하면 두 기능이 빠지므로, 다음 버전에서도 `Client` 저장소에서 합쳐 빌드합니다.

2026-12-25 확인: `main`이 `a77dbf9`까지 진행됐고 버전 번호는 1.2.3 그대로입니다. 같은 로컬 수정을 합쳐 빌드한 `kokonut-client-1.2.3.jar`(SHA-256 `265ea2304e2e2dfd1009b7aacfe81e28472e702697d8a0424e84e020125a4c02`)를 1.0.10(sequence 16)에 포함했습니다. 파일명이 1.0.8·1.0.9와 같으므로 해시로 구분합니다.

2026-12-27 확인: 승강기 스크롤이 `main`에 병합됐고, `0ba1745`에서 웨이스톤 목록까지 넓어졌습니다. 버전 번호는 1.2.3 그대로입니다. 로컬 수정인 자동 재접속과 Jade 출처 문구를 합쳐 빌드한 `kokonut-client-1.2.3.jar`(SHA-256 `cd98530096921e075cad854a7ee7e2ff2b8a37fdc520d3f5d8eaa5c6a26d4f95`)를 1.0.11(sequence 17)에 포함했습니다.

향후 릴리스는 `gh api repos/onestarluv/kokonut_client/releases`로 확인합니다. 호환되는 새 JAR이 나오면 인증된 GitHub에서 내려받아 `config/mods`의 사본을 교체하고, `distribution.sources.json`의 `sourcePath`, `targetPath`, 버전·해시·크기를 함께 갱신합니다. `sourceType: bundled` 파일도 해시를 확인한 뒤 `mods.zip`에 포함하므로 일반 사용자에게 GitHub 인증 정보를 전달하지 않습니다. 로컬 사본의 버전을 영구 고정하지 않습니다.
