import assert from 'node:assert/strict'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import { createInitialState } from '../src/app/state.js'
import { renderNoticeMarkdown } from '../src/components/notice-markdown.js'
import { DEFAULT_NOTICE_FEED, NOTICE_REFRESH_INTERVAL_MS, refreshNoticeCards } from '../src/services/notices.js'
import { renderNoticesView } from '../src/views/notices.js'

function openNotices(t){
    const dom = new JSDOM()
    Object.assign(globalThis, { window: dom.window, document: dom.window.document, Node: dom.window.Node })
    t.after(() => {
        dom.window.close()
        delete globalThis.Node
        delete globalThis.document
        delete globalThis.window
    })

    const state = createInitialState()
    state.activeView = 'notices'
    state.bootstrap = {
        appConfig: {
            discordNotices: {
                enabled: true,
                endpointUrl: 'https://example.test/notices?refresh=old',
                fallbackCards: [{ title: '기본 공지', body: '기본 안내입니다.' }]
            }
        }
    }
    return {
        state,
        render: () => document.body.replaceChildren(renderNoticesView(state))
    }
}

test('Discord Markdown produces headings, inline emphasis, lists, quotes, and code', (t) => {
    openNotices(t)
    const body = renderNoticeMarkdown([
        '## 개발 현황',
        '**필수** · *선택* · __밑줄__ · ~~이전 버전~~',
        '서버 주소는 `map.gomsv.kr`입니다.',
        '',
        '3. 패치를 다운로드하세요.',
        '   - 최신 버전으로 설치하세요.',
        '',
        '> 배포 일정은 미리보기에서 확인하세요.',
        '',
        '```text',
        'a < b',
        '```'
    ].join('\n'))

    assert.equal(body.querySelector('h5').textContent, '개발 현황')
    assert.equal(body.querySelector('strong').textContent, '필수')
    assert.equal(body.querySelector('em').textContent, '선택')
    assert.equal(body.querySelector('u').textContent, '밑줄')
    assert.equal(body.querySelector('del').textContent, '이전 버전')
    assert.equal(body.querySelector('p code').textContent, 'map.gomsv.kr')
    assert.ok(body.querySelector('p br'))
    assert.equal(body.querySelector('ol').start, 3)
    assert.equal(body.querySelector('ol > li > ul > li').textContent, '최신 버전으로 설치하세요.')
    assert.equal(body.querySelector('blockquote').textContent, '배포 일정은 미리보기에서 확인하세요.')
    assert.equal(body.querySelector('pre > code').textContent, 'a < b')
})

test('notice formatting keeps raw HTML inert and routes HTTPS links through the launcher opener', (t) => {
    openNotices(t)
    const image = 'https://cdn.discordapp.com/attachments/123/456/image.png?ex=abc&hm=signature'
    const body = renderNoticeMarkdown([
        '텍스트 <script>window.bad = true</script> <img src="x" onerror="bad()">',
        '',
        '[차단](javascript:bad%28%29) [로컬](file:///C:/Windows/) [아이디](https://user@github.com/)',
        '',
        '[원본 **문서**](https://github.com/egoverse/readme)',
        '',
        '![외부 이미지](https://example.test/image.png)',
        '',
        `![공지 이미지](${image})`
    ].join('\n'))

    assert.match(body.textContent, /<script>/)
    assert.equal(body.querySelector('script, [onerror], a[href]'), null)
    const links = body.querySelectorAll('[data-external-url]')
    assert.equal(links.length, 1)
    assert.equal(links[0].dataset.externalUrl, 'https://github.com/egoverse/readme')
    assert.equal(links[0].querySelector('strong').textContent, '문서')
    const images = body.querySelectorAll('img')
    assert.equal(images.length, 1)
    assert.equal(images[0].getAttribute('src'), image)
    assert.equal(images[0].alt, '공지 이미지')
    assert.equal(images[0].closest('button').dataset.noticeMediaUrl, image)

    const linkedImage = renderNoticeMarkdown(`[![문서 미리보기](${image})](https://github.com/egoverse/readme)`)
    assert.ok(linkedImage.querySelector('[data-external-url] img'))
    assert.equal(linkedImage.querySelector('button button'), null)
})

test('notice cards hide standalone Discord pings while keeping announcements with text or media', async (t) => {
    const { state, render } = openNotices(t)
    const imageUrl = 'https://cdn.discordapp.com/attachments/123/456/notice.png'
    t.mock.method(globalThis, 'fetch', async () => Response.json({ notices: [
        { title: '단독 멘션', body: '@here' },
        { title: '여러 멘션', body: '  @everyone\n@here  ' },
        { title: '점검 안내', body: '@everyone\n오늘 저녁에 점검합니다.' },
        { title: '이미지 안내', body: '@here', imageUrl }
    ] }))

    await refreshNoticeCards(state, { render })

    const titles = Array.from(document.querySelectorAll('.notice-card__title'), title => title.textContent)
    assert.deepEqual(titles, ['점검 안내', '이미지 안내'])
    assert.match(document.querySelector('.notice-card__body').textContent, /오늘 저녁에 점검합니다\./)
    assert.equal(document.querySelector('[data-notice-media-type="image"]').dataset.noticeMediaUrl, imageUrl)
    assert.equal(document.querySelector('.content-page__count').textContent, '2건')
})

test('notice cards accept signed images and on-demand MP4 while retaining legacy images', async (t) => {
    const { state, render } = openNotices(t)
    const image = 'https://cdn.discordapp.com/attachments/123/456/notice.png?ex=abc&hm=xyz'
    const video = 'https://media.discordapp.net/attachments/123/457/preview.mp4?ex=abc&hm=xyz'
    t.mock.method(globalThis, 'fetch', async () => Response.json({ notices: [
        { title: '기존 공지', imageUrl: image, body: '내용' },
        { media: [
            null,
            { type: 'video', url: 'https://cdn.discordapp.com.outside.test/blocked.mp4' },
            { type: 'video', url: video, label: 'preview.mp4' }
        ] }
    ] }))

    await refreshNoticeCards(state, { render })

    assert.equal(document.querySelector('[data-notice-media-type="image"]').dataset.noticeMediaUrl, image)
    const videoButtons = document.querySelectorAll('[data-notice-media-type="video"]')
    assert.equal(videoButtons.length, 1)
    assert.equal(videoButtons[0].dataset.noticeMediaUrl, video)
    assert.equal(videoButtons[0].textContent, 'preview.mp4')
    assert.equal(document.querySelector('video'), null)
    assert.equal(videoButtons[0].closest('.notice-card').querySelector('.notice-card__body'), null)
})

test('direct Discord media links render within the body using the current attachment URL', async (t) => {
    const { state, render } = openNotices(t)
    const oldUrl = 'https://media.discordapp.net/attachments/123/456/guide.png?ex=old&hm=signed-old'
    const latestUrl = 'https://cdn.discordapp.com/attachments/123/456/guide.png?ex=new&hm=signed-new'
    const video = 'https://cdn.discordapp.com/attachments/123/457/clip.MP4?ex=new&hm=signed-new'
    t.mock.method(globalThis, 'fetch', async () => Response.json({ notices: [{
        title: '미디어 공지',
        body: `본문 도입\n\n${oldUrl}\n\n[영상 설명](${video})\n\n[다른 자료](https://example.test/other.png)`,
        media: [{ type: 'image', url: latestUrl, label: '가이드' }]
    }] }))

    await refreshNoticeCards(state, { render })
    assert.equal(document.querySelector('.notice-card__media'), null)
    const body = document.querySelector('.notice-card__body')
    assert.equal(body.querySelector('button[data-notice-media-type="image"] img').src, latestUrl)
    assert.equal(body.querySelector('button[data-notice-media-type="video"]').dataset.noticeMediaUrl, video)
    assert.match(body.textContent, /본문 도입/)
    assert.match(body.textContent, /영상 설명/)
    assert.equal(body.querySelector('[data-external-url]').dataset.externalUrl, 'https://example.test/other.png')
})

test('an MP4 reporting audio but no picture retries in a compatible format only once', async (t) => {
    openNotices(t)
    document.body.innerHTML = '<main id="notice-media-viewport"></main>'
    const original = 'https://cdn.discordapp.com/attachments/123/456/legacy.mp4?ex=abc&hm=signed'
    const compatible = 'http://asset.localhost/compatible.mp4'
    window.__EGOVERSE_NOTICE_MEDIA__ = { type: 'video', url: original, label: 'legacy.mp4' }
    const calls = []
    window.__TAURI_INTERNALS__ = {
        async invoke(command, args){
            calls.push([command, args])
            return 'C:/Temp/compatible.mp4'
        },
        convertFileSrc: () => compatible
    }
    t.mock.method(window.HTMLMediaElement.prototype, 'pause', () => {})
    t.mock.method(window.HTMLMediaElement.prototype, 'load', () => {})

    await import('../src/app/notice-media-window.js?compatibility')
    const initialPlayer = document.querySelector('video')
    assert.equal(initialPlayer.src, original)
    initialPlayer.dispatchEvent(new window.Event('loadedmetadata'))
    initialPlayer.dispatchEvent(new window.Event('error'))
    assert.match(document.querySelector('[role="status"]').textContent, /변환하고 있습니다/)

    await new Promise(resolve => setImmediate(resolve))
    assert.deepEqual(calls, [['prepare_notice_video', { url: original }]])
    const compatiblePlayer = document.querySelector('video')
    assert.equal(compatiblePlayer.src, compatible)
    compatiblePlayer.dispatchEvent(new window.Event('error'))
    assert.match(document.querySelector('[role="status"]').textContent, /재생할 수 없습니다/)
    assert.equal(calls.length, 1)
})

test('tabs load their own feeds and a late response cannot overwrite the active tab', async (t) => {
    const { state, render } = openNotices(t)
    let finishAnnouncements
    const calls = []
    t.mock.method(globalThis, 'fetch', (url) => {
        calls.push(url)
        if(url.endsWith('/notices')){
            return new Promise(resolve => { finishAnnouncements = resolve })
        }
        return Promise.resolve(Response.json({ notices: [] }))
    })

    const announcementRequest = refreshNoticeCards(state, { render })
    assert.equal(document.querySelector('[aria-pressed="true"]').textContent, '공지사항')
    state.noticeFeedId = 'maintenance'
    await refreshNoticeCards(state, { render })
    finishAnnouncements(Response.json({ notices: [{ title: '최신 공지', body: '공지 내용' }] }))
    await announcementRequest

    assert.deepEqual(calls, ['https://example.test/notices', 'https://example.test/notices/maintenance'])
    assert.equal(document.querySelector('[aria-pressed="true"]').textContent, '점검')
    assert.equal(document.querySelector('.notice-empty').textContent, '아직 등록된 글이 없습니다.')
    assert.equal(document.querySelector('.notice-card'), null)
    assert.equal(state.noticeFeeds[DEFAULT_NOTICE_FEED].cards[0].title, '최신 공지')
})

test('the patch-notes tab shows available posts and retains them across a refresh failure', async (t) => {
    const { state, render } = openNotices(t)
    state.noticeFeedId = 'patch-notes'
    let fail = false
    t.mock.method(console, 'error', () => {})
    t.mock.method(globalThis, 'fetch', async (url) => {
        assert.equal(url, 'https://example.test/notices/patch-notes')
        if(fail){
            return Response.json({}, { status: 503 })
        }
        return Response.json({
            unavailableChannels: ['버그 목록'],
            notices: [{ eyebrow: '핫픽스', title: '최근 핫픽스', body: '### 변경사항\n**수정 완료**' }]
        })
    })

    await refreshNoticeCards(state, { render })
    assert.equal(document.querySelector('[aria-pressed="true"]').textContent, '패치노트')
    assert.equal(document.querySelector('.notice-card__meta').textContent, '핫픽스')
    assert.match(document.querySelector('.notice-feedback').textContent, /버그 목록/)
    assert.equal(document.querySelector('.notice-card__body h6').textContent, '변경사항')
    fail = true
    await refreshNoticeCards(state, { render, force: true })
    assert.equal(document.querySelector('.notice-card__title').textContent, '최근 핫픽스')
    assert.equal(document.querySelector('.notice-feedback button').textContent, '다시 시도')
    assert.match(document.querySelector('.notice-feedback').textContent, /불러오지 못했습니다/)
    fail = false
    await refreshNoticeCards(state, { render })
    assert.equal(state.noticeFeeds['patch-notes'].failed, false)
})

test('revisiting a fresh feed reuses its cards until expiry or an endpoint change', async (t) => {
    const { state, render } = openNotices(t)
    let now = 100
    t.mock.method(performance, 'now', () => now)
    const fetch = t.mock.method(globalThis, 'fetch', async () => Response.json({ notices: [] }))

    await refreshNoticeCards(state, { render })
    state.noticeFeedId = 'maintenance'
    await refreshNoticeCards(state, { render })
    state.noticeFeedId = DEFAULT_NOTICE_FEED
    now += NOTICE_REFRESH_INTERVAL_MS - 1
    await refreshNoticeCards(state, { render })
    assert.equal(fetch.mock.callCount(), 2)
    now += 1
    await refreshNoticeCards(state, { render })
    assert.equal(fetch.mock.callCount(), 3)
    state.bootstrap.appConfig.discordNotices.endpointUrl = 'https://new.example.test/notices'
    await refreshNoticeCards(state, { render })
    assert.equal(fetch.mock.callCount(), 4)
    assert.equal(fetch.mock.calls[3].arguments[0], 'https://new.example.test/notices')
})
