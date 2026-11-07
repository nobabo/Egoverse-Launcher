# Egoverse Launcher Agent Notes

- Windows Tauri v2 런처입니다. 한국어로 응답합니다.
- 개발: `pnpm dev`. Rust 변경 감시: `pnpm dev:backend`. 빌드: `pnpm build`.
- 검증: `pnpm lint`, `pnpm test`, `pnpm format:check`, `cargo test --locked --manifest-path src-tauri/Cargo.toml`.
- Windows Cargo 경로는 `cmd.exe /c where cargo`로 확인합니다.
- `src/vendor/tauri`는 프런트엔드가 직접 import하는 런타임 소스이므로 유지합니다.
- `config/fabric-profile.snapshot.json`은 `include_bytes!` 입력입니다. 원문과 잠금파일을 함께 유지합니다.
- 번들 설정은 seed 기본값입니다. 클라이언트 설정을 실행할 때마다 덮어쓰지 않습니다.
- 런처 주 화면의 버튼은 SVG/icon을 사용하고 `aria-label`과 `title`로 이름을 제공합니다.
- 인증 변경 시 PKCE, 로그 비밀정보 제거, DPAPI 실패 복구, 브라우저와 다운로드 allowlist를 각각 검토합니다.
- 위키 기능은 형제 폴더 `../Wiki`에서 작업합니다.
- 이전 서버의 `.files`, 로고, 배경, 폰트, 설치 이미지, 빌드 산출물과 비밀 설정을 가져오지 않습니다.
- 새 운영 환경의 주소, 앱 식별자, 저장 경로와 공개키는 README의 설정 위치에서 명시적으로 변경합니다.
- 모드팩 갱신·배포 전 `kokonut-client`의 GitHub 릴리스를 확인하고 호환되는 새 버전이 있으면 적용합니다. `1.1.0`에 고정하거나 Modrinth에 없다는 이유로 제외하지 않습니다. 저장소와 교체·해시 갱신·검증 절차는 README의 `Kokonut Client 업데이트 확인`을 따릅니다.
- 런처는 `.files/fonts`에서 제공한 글꼴을 사용합니다. 배포용 사본과 라이선스는 `src/assets/fonts`에 포함하고 메인·설정·공지·알림창의 글꼴을 함께 맞춥니다.
