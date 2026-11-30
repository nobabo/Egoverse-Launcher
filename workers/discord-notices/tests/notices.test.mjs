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
    assert.equal(response.headers.get('access-control-allow-origin'), '*')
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
        return response()
    })
    const env = {
        DISCORD_BOT_TOKEN: 'test-only',
        DISCORD_CHANNEL_ID: '123',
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
        request(query = '') {
            return worker.fetch(new Request('https://example.test/notices' + query), env, {})
        }
    }
}

test('legacy refresh and arbitrary queries share a cache entry', async (t) => {
    const harness = setup(t)
    for (const query of ['', '?refresh=1', '?refresh=2&random=anything']) {
        const response = await harness.request(query)
        assert.equal(response.status, 200)
        assert.equal((await response.json()).notices[0].body, 'hello')
    }
    assert.equal(harness.count(), 1)
    harness.env.DISCORD_CHANNEL_ID = 'changed'
    await harness.request()
    assert.equal(harness.count(), 2)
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
    assert.equal(payload.notices[0].body, 'notice.png')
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
