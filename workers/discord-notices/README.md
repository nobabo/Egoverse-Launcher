# Egoverse Notices Worker

에고버스 런처의 공지 API입니다. 현재 `NOTICE_SOURCE=bundled`로 `src/notices.js`의 기본 공지를 제공합니다.
Discord 연결 후에는 공지 채널의 최근 메시지 최대 20개를 제공합니다. Discord REST API v10을 사용하며,
일반 메시지, 임베드, 첨부 이미지, 전달 메시지와 Components V2의 텍스트·갤러리·썸네일을 읽습니다.

- Worker: `egoverse-notices`
- 서버(길드): `1510900749381406891`
- 공지 채널: `1529193897149075718`
- 연결 예정 봇: `에고버스#2961`의 Bot Token으로 인증합니다. 이름이나 태그만으로는 인증할 수 없습니다.
- 공지: [notices](https://egoverse-notices.yjh802637.workers.dev/notices)
- 설정 상태: [health](https://egoverse-notices.yjh802637.workers.dev/health)

서버와 채널 ID는 `wrangler.toml`에 저장되어 있으며, 봇 연결은 추후 진행합니다. 현재 모드에는 토큰이 필요하지 않습니다.

## 추후 봇 연결

1. [Discord Developer Portal](https://discord.com/developers/applications)에서 `에고버스#2961` 봇의 **Message Content Intent**를 켭니다.
2. 봇을 위 서버에 추가하고, 공지 채널의 **채널 보기(View Channel)**, **메시지 기록 보기(Read Message History)** 권한을 부여합니다.
3. 프로젝트 루트의 PowerShell에서 토큰을 등록합니다. 토큰은 Wrangler의 비공개 입력창에 넣습니다.

```powershell
pnpm --filter egoverse-discord-notices-worker exec wrangler secret put DISCORD_BOT_TOKEN
```

4. `wrangler.toml`에서 `NOTICE_SOURCE`를 `discord`로 바꾸고, 필수 secret 선언을 추가합니다.

```toml
[secrets]
required = ["DISCORD_BOT_TOKEN"]
```

5. 코드와 설정을 함께 배포합니다.

```powershell
pnpm --filter egoverse-discord-notices-worker run deploy:check
pnpm --filter egoverse-discord-notices-worker run deploy
```

필수 secret을 선언하면 토큰이 없는 Discord 모드 배포를 차단할 수 있습니다.
토큰은 Cloudflare secret에만 저장하며 소스, 런처 설정, 명령 인자나 채팅에 넣지 않습니다.
`secret put`은 현재 Worker의 새 버전을 즉시 배포하므로, 토큰 등록 뒤 코드와 설정도 `deploy`로 함께 배포합니다.

`/health`의 `configured`는 필요한 설정과 바인딩의 존재만 확인하며 Discord 연결 성공을 보장하지 않습니다.
배포 후 `/notices`에서 HTTP 200, `source: "discord"`, 위 공지 채널 ID와 실제 공지 내용을 확인합니다.
401은 토큰, 403/404는 봇 초대·채널 ID·접근 권한을 확인합니다. 메시지가 있는데 본문이 비어 있다면
Message Content Intent를 확인하고, 공지가 아예 반환되지 않으면 메시지 기록 보기 권한도 확인합니다.

## 검증과 기본 공지 배포

Wrangler `4.158.0`과 의존성은 루트 `pnpm-lock.yaml`에 고정합니다.

```powershell
pnpm install --frozen-lockfile
pnpm test
pnpm --filter egoverse-discord-notices-worker run deploy:check
pnpm --filter egoverse-discord-notices-worker run deploy
```

실제 Discord로 로컬 개발하려면 이 폴더에 `.dev.vars`를 만들고 `DISCORD_BOT_TOKEN`을 저장한 뒤
`pnpm --filter egoverse-discord-notices-worker run dev`를 실행합니다. `.dev.vars`는 Git에서 제외되며 운영에 자동 업로드되지 않습니다.
테스트는 모의 Discord 응답을 사용하므로 실제 봇 권한 검증은 별도로 필요합니다.

`NOTICE_SOURCE=bundled`에서는 `src/notices.js`의 기본 공지를 제공하고 Discord를 호출하지 않습니다.
Discord 연결 후 기본 공지 모드로 되돌리려면 `wrangler.toml`의 `[secrets]` 필수 선언도 제거합니다.

모든 `/notices` 쿼리는 같은 채널/서버/공지 개수의 캐시를 공유합니다. 정상 응답은 기본 60초 캐시하며,
Discord 캐시 미스는 Cloudflare 위치별 10초에 5회로 제한합니다. 429 응답의 Retry-After를 따르고
일시 오류는 짧게 캐시합니다. 이 제한은 전역 Discord 할당량을 보장하지 않습니다.

공식 문서: [Discord 메시지 조회](https://docs.discord.com/developers/resources/message#get-channel-messages),
[Message Content Intent](https://docs.discord.com/developers/events/gateway#message-content-intent),
[Wrangler 설치·업데이트](https://developers.cloudflare.com/workers/wrangler/install-and-update/),
[Workers secrets](https://developers.cloudflare.com/workers/configuration/secrets/).
