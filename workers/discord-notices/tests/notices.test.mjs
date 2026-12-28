import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import worker from '../src/index.js'

test('bundled Egoverse notices work without Discord credentials or bindings', async () => {
    const response = await worker.fetch(
        new Request('https://example.test/notices?refresh=1'),
        { NOTICE_SOURCE: 'bundled' },
        {}
    )
    assert.equal(response.status, 200)
    assert.equal(response.headers.get('access-control-allow-origin'), null)
    assert.equal(response.headers.get('x-content-type-options'), 'nosniff')
    const payload = await response.json()
    const { address } = JSON.parse(readFileSync(new URL('../../../config/server.manifest.json', import.meta.url), 'utf8'))
    assert.equal(payload.source, 'egoverse')
    assert.ok(payload.notices.length > 0)
    assert.equal(payload.notices[0].body.split('\n').at(-1), `서버 주소: ${address}`)
})

function setup(t, response = () => Response.json([{ id: '1', content: 'hello' }])) {
    const cache = new Map()
    const requests = []
    let upstreamCalls = 0
    let allowed = true
    const previous = globalThis.caches
    t.after(() => {
        globalThis.caches = previous
    })
    globalThis.caches = {
        default: {
            async match(request) {
                return cache.get(request.url)?.clone()
            },
            async put(request, value) {
                cache.set(request.url, value)
            }
        }
    }
    t.mock.method(globalThis, 'fetch', async (url, options) => {
        upstreamCalls++
        requests.push({ url, options })
        assert.ok(options.signal instanceof AbortSignal)
        return response(url)
    })
    const env = {
        DISCORD_BOT_TOKEN: 'test-only',
        DISCORD_CHANNEL_ID: '123',
        DISCORD_MAINTENANCE_CHANNEL_ID: '124',
        DISCORD_PATCH_NOTES_CHANNEL_ID: '125',
        DISCORD_BUG_LIST_CHANNEL_ID: '126',
        DISCORD_HOTFIX_CHANNEL_ID: '127',
        DISCORD_PREVIEW_CHANNEL_ID: '128',
        DISCORD_GUILD_ID: '456',
        NOTICE_UPSTREAM_LIMITER: {
            async limit() {
                return { success: allowed }
            }
        }
    }
    return {
        env,
        cache,
        requests,
        count: () => upstreamCalls,
        block() {
            allowed = false
        },
        request(query = '', path = '/notices') {
            return worker.fetch(new Request('https://example.test' + path + query), env, {})
        }
    }
}

test('shared cache entries cannot grant CORS permission to a different origin', async (t) => {
    const harness = setup(t)
    const fetchWithOrigin = origin => worker.fetch(new Request('https://example.test/notices', {
        headers: { origin }
    }), harness.env, {})
    for (const origin of ['http://tauri.localhost', 'https://tauri.localhost']) {
        const response = await fetchWithOrigin(origin)
        assert.equal(response.headers.get('access-control-allow-origin'), origin)
        assert.match(response.headers.get('vary'), /Origin/)
        assert.equal(response.headers.get('x-content-type-options'), 'nosniff')
    }
    const denied = await fetchWithOrigin('https://tauri.localhost.example.test')
    assert.equal(denied.status, 403)
    assert.equal(denied.headers.get('access-control-allow-origin'), null)
    assert.equal((await harness.request()).headers.get('access-control-allow-origin'), null)
    assert.equal(harness.count(), 1)
})

test('Discord retry delay rounds fractional seconds up', async (t) => {
    const harness = setup(t, () => Response.json({}, { status: 429, headers: { 'retry-after': '0.25' } }))
    const result = await harness.request()
    assert.equal(result.headers.get('retry-after'), '1')
    assert.equal(result.headers.get('cache-control'), 'public, max-age=1')
})

test('deep Discord components and SVGs are excluded while raster images remain usable', async (t) => {
    let nested = { content: 'deep', media: { url: 'https://cdn.discordapp.com/deep.png' } }
    for (let i = 0; i < 12; i++) nested = { components: [nested] }
    const harness = setup(t, () => Response.json([{
        id: 'limited',
        components: [{ content: 'visible' }, nested],
        attachments: [
            { url: 'https://cdn.discordapp.com/image.png', content_type: 'image/svg+xml' },
            { url: 'https://cdn.discordapp.com/fake.svg', content_type: 'image/png' },
            { url: 'https://cdn.discordapp.com/ok.png', content_type: 'image/png' }
        ]
    }]))
    const [notice] = (await (await harness.request()).json()).notices
    assert.equal(notice.body, 'visible')
    assert.deepEqual(notice.media.map(item => item.url), ['https://cdn.discordapp.com/ok.png'])
})

test('legacy refresh and arbitrary queries share a cache entry', async (t) => {
    const harness = setup(t)
    for (const query of ['', '?refresh=1', '?refresh=2&random=anything']) {
        const response = await harness.request(query)
        assert.equal(response.status, 200)
        assert.equal((await response.json()).notices[0].body, 'hello')
    }
    assert.equal(harness.count(), 1)
    harness.env.DISCORD_CHANNEL_ID = '129'
    await harness.request()
    assert.equal(harness.count(), 2)
})

test('maintenance and preview use only their configured channels and ignore caller channel IDs', async (t) => {
    const harness = setup(t)
    for (const [path, channelId, label] of [
        ['/notices/maintenance', '124', '점검'],
        ['/notices/preview', '128', '미리보기']
    ]) {
        const response = await harness.request('?channel=999&refresh=1', path)
        const payload = await response.json()
        assert.equal(response.status, 200)
        assert.equal(payload.channelId, channelId)
        assert.equal(payload.notices[0].eyebrow, label)
        assert.equal(payload.notices[0].url, `https://discord.com/channels/456/${channelId}/1`)
        await harness.request('?channel=888', path)
    }
    assert.equal((await harness.request('', '/notices/999')).status, 404)
    assert.deepEqual(harness.requests.map(({ url }) => new URL(url).pathname), [
        '/api/v10/channels/124/messages',
        '/api/v10/channels/128/messages'
    ])
})

test('patch notes merge patch, bug-list and hotfix posts in descending timestamp order', async (t) => {
    const dates = { 125: '01', 126: '03', 127: '02' }
    const harness = setup(t, (url) => {
        const id = new URL(url).pathname.split('/').at(-2)
        return Response.json([{ id, content: `공지 ${id}`, timestamp: `2026-11-${dates[id]}T12:00:00Z` }])
    })
    const path = '/notices/patch-notes'
    const payload = await (await harness.request('', path)).json()
    assert.deepEqual(payload.channelIds, ['125', '126', '127'])
    assert.deepEqual(
        payload.notices.map(({ eyebrow, body }) => [eyebrow, body]),
        [['버그 목록', '공지 126'], ['핫픽스', '공지 127'], ['패치노트', '공지 125']]
    )
    assert.deepEqual(await (await harness.request('?refresh=now', path)).json(), payload)
    assert.equal(harness.count(), 3)
    harness.env.NOTICE_LIMIT = '2'
    assert.deepEqual(
        (await (await harness.request('', path)).json()).notices.map(({ eyebrow }) => eyebrow),
        ['버그 목록', '핫픽스']
    )
})

test('patch notes remain usable when one channel fails and identify the unavailable source', async (t) => {
    const harness = setup(t, (url) => {
        if (new URL(url).pathname.includes('/126/')) {
            return Response.json({ private: 'upstream detail' }, { status: 403 })
        }
        return Response.json([{ id: '1', content: '정상 공지' }])
    })
    const response = await harness.request('', '/notices/patch-notes')
    const payload = await response.json()
    assert.equal(response.status, 200)
    assert.equal(response.headers.get('cache-control'), 'no-store')
    assert.deepEqual(payload.channelIds, ['125', '127'])
    assert.deepEqual(payload.unavailableChannels, ['버그 목록'])
    assert.deepEqual(payload.notices.map(({ eyebrow }) => eyebrow), ['패치노트', '핫픽스'])
    assert.doesNotMatch(JSON.stringify(payload), /upstream detail/)
})

test('rate limiting stops Discord calls but does not deny cache hits', async (t) => {
    const harness = setup(t)
    await harness.request()
    harness.block()
    assert.equal((await harness.request('?refresh=3')).status, 200)
    harness.cache.clear()
    const response = await harness.request()
    assert.equal(response.status, 429)
    assert.equal(response.headers.get('retry-after'), '10')
    assert.equal(harness.count(), 1)
})

test('Discord 429 is cached with Retry-After instead of repeatedly calling upstream', async (t) => {
    const harness = setup(t, () => Response.json({}, { status: 429, headers: { 'retry-after': '120' } }))
    const response = await harness.request()
    assert.equal(response.status, 429)
    assert.equal(response.headers.get('cache-control'), 'public, max-age=120')
    assert.equal(response.headers.get('retry-after'), '120')
    await harness.request('?refresh=4')
    assert.equal(harness.count(), 1)
})

test('upstream failures return bounded retryable errors without leaking details', async (t) => {
    const harness = setup(t, () => {
        throw new Error('test-only token or internal detail')
    })
    const response = await harness.request()
    assert.equal(response.status, 502)
    assert.doesNotMatch(await response.text(), /test-only/)
    await harness.request()
    assert.equal(harness.count(), 1)
})

test('an upstream redirect is rejected without forwarding bot credentials', async (t) => {
    const harness = setup(t, () => Response.redirect('https://other.example/messages', 302))
    const response = await harness.request()
    assert.equal(harness.requests[0].options.redirect, 'manual')
    assert.equal(response.status, 502)
    assert.equal(response.headers.get('location'), null)
    assert.equal(harness.count(), 1)
})

test('a missing limiter fails closed before using the bot token', async (t) => {
    const harness = setup(t)
    delete harness.env.NOTICE_UPSTREAM_LIMITER
    assert.equal((await harness.request()).status, 503)
    assert.equal(harness.count(), 0)
})

test('Discord REST requests use the bot token, bound the limit and normalize notice metadata', async (t) => {
    const harness = setup(t, () =>
        Response.json([
            {
                id: '789',
                content: '새로운 서버 공지입니다.',
                timestamp: '2026-11-06T03:00:00.000Z',
                author: { username: '에고버스', discriminator: '2961' },
                embeds: [{ title: '서버 업데이트', image: { url: 'https://cdn.discordapp.com/update.png' } }]
            }
        ])
    )
    harness.env.NOTICE_LIMIT = '999'
    const response = await harness.request()
    assert.equal(response.status, 200)
    const payload = await response.json()
    assert.deepEqual(payload, {
        source: 'discord',
        channelId: '123',
        notices: [
            {
                eyebrow: 'DISCORD',
                title: '서버 업데이트',
                body: '새로운 서버 공지입니다.',
                imageUrl: 'https://cdn.discordapp.com/update.png',
                media: [{ type: 'image', url: 'https://cdn.discordapp.com/update.png' }],
                url: 'https://discord.com/channels/456/123/789',
                publishedAt: '2026-11-06T03:00:00.000Z'
            }
        ]
    })
    assert.equal(harness.requests[0].url, 'https://discord.com/api/v10/channels/123/messages?limit=20')
    assert.equal(harness.requests[0].options.headers.authorization, 'Bot test-only')
    assert.doesNotMatch(JSON.stringify(payload), /test-only/)
})

test('Components V2 containers include text, gallery images and section thumbnails', async (t) => {
    const harness = setup(t, () =>
        Response.json([
            {
                id: 'gallery',
                components: [
                    {
                        type: 17,
                        components: [
                            { type: 10, content: '갤러리 공지' },
                            {
                                type: 12,
                                items: [
                                    {
                                        media: {
                                            url: 'attachment://gallery.png',
                                            proxy_url: 'https://media.discordapp.net/attachments/gallery.png'
                                        }
                                    }
                                ]
                            }
                        ]
                    }
                ]
            },
            {
                id: 'section',
                components: [
                    {
                        type: 9,
                        components: [{ type: 10, content: '섹션 공지' }],
                        accessory: { type: 11, media: { url: 'https://cdn.discordapp.com/thumbnail.png' } }
                    }
                ]
            }
        ])
    )
    const payload = await (await harness.request()).json()
    assert.deepEqual(
        payload.notices.map(({ body, imageUrl }) => ({ body, imageUrl })),
        [
            { body: '갤러리 공지', imageUrl: 'https://media.discordapp.net/attachments/gallery.png' },
            { body: '섹션 공지', imageUrl: 'https://cdn.discordapp.com/thumbnail.png' }
        ]
    )
})

test('signed Discord image attachment URLs retain their query parameters', async (t) => {
    const imageUrl = 'https://cdn.discordapp.com/attachments/123/456/notice.png?ex=123&is=456&hm=signature'
    const harness = setup(t, () =>
        Response.json([
            {
                id: 'attachment',
                attachments: [{ filename: 'notice.png', url: imageUrl }]
            }
        ])
    )
    const payload = await (await harness.request()).json()
    assert.equal(payload.notices[0].imageUrl, imageUrl)
    assert.equal(payload.notices[0].body, '')
})

test('mixed Discord attachments publish original media URLs without fetching files', async (t) => {
    const image = 'https://cdn.discordapp.com/attachments/123/456/notice.png?ex=abc&hm=xyz'
    const video = 'https://cdn.discordapp.com/attachments/123/457/preview.MP4?ex=abc&hm=xyz'
    const videoByMime = 'https://cdn.discordapp.com/attachments/123/458/preview?ex=abc&hm=xyz'
    const harness = setup(t, () => Response.json([{
        id: 'media',
        attachments: [
            { filename: 'notice.png', url: image, proxy_url: image.replace('cdn.discordapp.com', 'media.discordapp.net') },
            { filename: 'preview.MP4', url: video, content_type: 'application/octet-stream' },
            { url: videoByMime, content_type: 'video/mp4; codecs=avc1' },
            { filename: 'blocked.mp4', url: 'https://outside.example/blocked.mp4' },
            { filename: 'unsupported.webm', url: 'https://cdn.discordapp.com/unsupported.webm', content_type: 'video/webm' }
        ],
        components: [{ type: 12, items: [{ media: { url: image.replace('cdn.discordapp.com', 'media.discordapp.net') } }] }]
    }]))
    const { notices: [notice] } = await (await harness.request('', '/notices/preview')).json()
    assert.equal(notice.imageUrl, image)
    assert.equal(notice.body, 'blocked.mp4\nunsupported.webm')
    assert.deepEqual(notice.media, [
        { type: 'image', url: image, label: 'notice.png' },
        { type: 'video', url: video, label: 'preview.MP4' },
        { type: 'video', url: videoByMime }
    ])
    assert.equal(harness.count(), 1)
    assert.equal(new URL(harness.requests[0].url).hostname, 'discord.com')
})

test('a forwarded gallery containing only a video stays in the notice feed', async (t) => {
    const url = 'https://media.discordapp.net/attachments/123/456/gallery.mp4?ex=abc&hm=xyz'
    const harness = setup(t, () => Response.json([{
        id: 'forward',
        message_snapshots: [{ message: {
            components: [{ type: 12, items: [{ media: { url: 'attachment://gallery.mp4', proxy_url: url } }] }]
        } }]
    }]))
    const { notices: [notice] } = await (await harness.request()).json()
    assert.equal(notice.body, '')
    assert.equal(notice.imageUrl, undefined)
    assert.deepEqual(notice.media, [{ type: 'video', url }])
})

test('invalid upstream message lists return a cached error instead of pretending the channel is empty', async (t) => {
    const harness = setup(t, () => Response.json({ unexpected: 'private upstream detail' }))
    const response = await harness.request()
    assert.equal(response.status, 502)
    assert.doesNotMatch(await response.text(), /private upstream detail/)
    await harness.request()
    assert.equal(harness.count(), 1)
})

test('health reports configuration readiness without calling Discord or exposing the token', async (t) => {
    const harness = setup(t)
    const response = await worker.fetch(new Request('https://example.test/health'), harness.env, {})
    assert.equal(response.status, 200)
    assert.equal(response.headers.get('cache-control'), 'no-store')
    assert.deepEqual(await response.json(), {
        ok: true,
        source: 'discord',
        configured: true,
        guildId: '456',
        channelId: '123'
    })
    assert.equal(harness.count(), 0)
})

test('a missing bot token reports unready health and avoids any Discord request', async (t) => {
    const harness = setup(t)
    delete harness.env.DISCORD_BOT_TOKEN
    const health = await worker.fetch(new Request('https://example.test/health'), harness.env, {})
    assert.equal(health.status, 503)
    assert.equal((await health.json()).configured, false)
    const response = await harness.request()
    assert.equal(response.status, 503)
    assert.equal(harness.count(), 0)
})
