import { notices } from './notices.js'

const DISCORD_API_BASE_URL = 'https://discord.com/api/v10'
const MAX_NOTICE_LIMIT = 20

function applyCorsHeaders(headers) {
    headers.set('access-control-allow-origin', '*')
    headers.set('access-control-allow-methods', 'GET, OPTIONS')
    headers.set('access-control-allow-headers', 'content-type')
}
function jsonResponse(payload, init = {}, _env = {}, _request) {
    const headers = new Headers(init.headers)
    headers.set('content-type', 'application/json; charset=utf-8')
    applyCorsHeaders(headers)

    return new Response(JSON.stringify(payload), {
        ...init,
        headers
    })
}

function clampNoticeLimit(value) {
    const parsed = Number.parseInt(value, 10)

    if (Number.isNaN(parsed)) {
        return 4
    }

    return Math.min(Math.max(parsed, 1), MAX_NOTICE_LIMIT)
}

function positiveInteger(value, fallback) {
    const parsed = Number.parseInt(value, 10)

    if (Number.isNaN(parsed) || parsed < 1) {
        return fallback
    }

    return parsed
}

function publicAttachmentUrl(message) {
    const attachment = message.attachments?.find((item) => {
        const contentType = item.content_type || ''
        return contentType.startsWith('image/') || /\.(png|jpe?g|webp|gif)(?:[?#]|$)/i.test(item.url || '')
    })

    return attachment?.url
}

function firstText(...values) {
    for (const value of values) {
        if (typeof value !== 'string') {
            continue
        }

        const trimmedValue = value.trim()

        if (trimmedValue.length > 0) {
            return trimmedValue
        }
    }

    return ''
}

function embedBody(embed) {
    if (embed == null || typeof embed !== 'object') {
        return ''
    }

    const fieldText = Array.isArray(embed.fields)
        ? embed.fields
              .map((field) => {
                  const name = firstText(field.name)
                  const value = firstText(field.value)

                  if (name.length > 0 && value.length > 0) {
                      return `${name}\n${value}`
                  }

                  return firstText(value, name)
              })
              .filter(Boolean)
              .join('\n')
        : ''

    return firstText(embed.description, fieldText, embed.title)
}

function embedImageUrl(embed) {
    if (embed == null || typeof embed !== 'object') {
        return undefined
    }

    return embed.image?.url || embed.thumbnail?.url
}

function componentText(component) {
    if (component == null || typeof component !== 'object') {
        return ''
    }

    const ownText = firstText(
        component.content,
        component.text,
        component.label,
        component.title,
        component.description
    )
    const childText = Array.isArray(component.components)
        ? component.components.map(componentText).filter(Boolean).join('\n')
        : ''

    return firstText(ownText, childText)
}

function componentImageUrl(component) {
    if (component == null || typeof component !== 'object') {
        return undefined
    }

    const mediaUrl = firstText(component.media?.proxy_url, component.media?.url)
    if (mediaUrl) {
        return mediaUrl
    }

    const children = [
        ...(Array.isArray(component.items) ? component.items : []),
        ...(Array.isArray(component.components) ? component.components : []),
        component.accessory
    ]
    return children.map(componentImageUrl).find(Boolean)
}

function messageSources(message) {
    const sources = [message]

    if (message.referenced_message != null) {
        sources.push(message.referenced_message)
    }

    if (Array.isArray(message.message_snapshots)) {
        for (const snapshot of message.message_snapshots) {
            if (snapshot?.message != null) {
                sources.push(snapshot.message)
                continue
            }

            sources.push(snapshot)
        }
    }

    return sources
}

function messageBody(message) {
    for (const source of messageSources(message)) {
        const embed = source.embeds?.[0]
        const componentTexts = Array.isArray(source.components)
            ? source.components.map(componentText).filter(Boolean).join('\n')
            : ''
        const attachmentText = Array.isArray(source.attachments)
            ? source.attachments
                  .map((attachment) => firstText(attachment.description, attachment.filename))
                  .filter(Boolean)
                  .join('\n')
            : ''
        const pollText = firstText(source.poll?.question?.text)
        const body = firstText(source.content, embedBody(embed), componentTexts, pollText, attachmentText)

        if (body.length > 0) {
            return body
        }
    }

    return ''
}

function messageTitle(message) {
    for (const source of messageSources(message)) {
        const embed = source.embeds?.[0]
        const title = firstText(embed?.title, source.author?.global_name, source.author?.username)

        if (title.length > 0) {
            return title
        }
    }

    return '공지사항'
}

function messageImageUrl(message) {
    for (const source of messageSources(message)) {
        const imageUrl =
            publicAttachmentUrl(source) ||
            embedImageUrl(source.embeds?.[0]) ||
            source.components?.map(componentImageUrl).find(Boolean)

        if (imageUrl != null) {
            return imageUrl
        }
    }

    return undefined
}

function normalizeMessage(message, env) {
    const body = messageBody(message)

    if (body.length === 0) {
        return null
    }

    return {
        eyebrow: 'DISCORD',
        title: messageTitle(message),
        body,
        imageUrl: messageImageUrl(message),
        url: env.DISCORD_GUILD_ID
            ? `https://discord.com/channels/${env.DISCORD_GUILD_ID}/${env.DISCORD_CHANNEL_ID}/${message.id}`
            : undefined,
        publishedAt: message.timestamp
    }
}

async function fetchDiscordNotices(env) {
    const token = env.DISCORD_BOT_TOKEN
    const channelId = env.DISCORD_CHANNEL_ID

    if (!token || !channelId) {
        return {
            ok: false,
            status: 503,
            payload: {
                notices: [],
                error: 'DISCORD_BOT_TOKEN and DISCORD_CHANNEL_ID must be configured.'
            }
        }
    }

    const limit = clampNoticeLimit(env.NOTICE_LIMIT)
    const response = await fetch(`${DISCORD_API_BASE_URL}/channels/${channelId}/messages?limit=${limit}`, {
        signal: AbortSignal.timeout(8_000),
        headers: {
            authorization: `Bot ${token}`,
            accept: 'application/json'
        }
    })

    if (!response.ok) {
        return {
            ok: false,
            status: response.status,
            retryAfter: response.headers.get('retry-after'),
            payload: {
                notices: [],
                error: `Discord API returned ${response.status}.`
            }
        }
    }

    const messages = await response.json()
    if (!Array.isArray(messages)) {
        return {
            ok: false,
            status: 502,
            payload: { notices: [], error: 'Discord returned an invalid message list.' }
        }
    }
    const notices = messages.map((message) => normalizeMessage(message, env)).filter(Boolean)

    return {
        ok: true,
        status: 200,
        payload: {
            notices,
            source: 'discord',
            channelId
        }
    }
}

async function handleNotices(request, env, _ctx) {
    if (env.NOTICE_SOURCE === 'bundled') {
        return jsonResponse({ notices, source: 'egoverse' }, { headers: { 'cache-control': 'public, max-age=60' } })
    }

    const cache = caches.default
    // Ignore all caller query parameters, including refresh from older launchers.
    const url = new URL('/notices', request.url)
    url.searchParams.set('channel', env.DISCORD_CHANNEL_ID ?? '')
    url.searchParams.set('guild', env.DISCORD_GUILD_ID ?? '')
    url.searchParams.set('limit', String(clampNoticeLimit(env.NOTICE_LIMIT)))
    const cacheKey = new Request(url.toString())
    const cachedResponse = await cache.match(cacheKey)
    if (cachedResponse != null) {
        return cachedResponse
    }

    if (env.NOTICE_UPSTREAM_LIMITER == null) {
        return jsonResponse({ notices: [], error: 'Notice rate limiter is not configured.' }, { status: 503 })
    }
    const { success } = await env.NOTICE_UPSTREAM_LIMITER.limit({
        key: 'discord-notices:' + (env.DISCORD_CHANNEL_ID ?? '')
    })
    if (!success) {
        return jsonResponse(
            { notices: [], error: 'Please retry shortly.' },
            {
                status: 429,
                headers: { 'cache-control': 'no-store', 'retry-after': '10' }
            }
        )
    }

    let result
    try {
        result = await fetchDiscordNotices(env)
    } catch {
        result = {
            ok: false,
            status: 502,
            payload: { notices: [], error: 'Discord notices are temporarily unavailable.' }
        }
    }
    const ttl = result.ok
        ? Math.min(positiveInteger(env.CACHE_TTL_SECONDS, 60), 3600)
        : result.status === 429
          ? Math.min(positiveInteger(result.retryAfter, 60), 3600)
          : 5
    const headers = { 'cache-control': `public, max-age=${ttl}` }
    if (!result.ok) {
        headers['retry-after'] = String(ttl)
    }
    const response = jsonResponse(result.payload, { status: result.status, headers })
    // Await the small cache write so subsequent requests see it immediately.
    try {
        await cache.put(cacheKey, response.clone())
    } catch {
        console.warn('Notice cache write failed.')
    }
    return response
}

export default {
    async fetch(request, env, ctx) {
        if (request.method === 'OPTIONS') {
            const headers = new Headers()
            applyCorsHeaders(headers)
            return new Response(null, { status: 204, headers })
        }

        const url = new URL(request.url)

        if (request.method !== 'GET') {
            return jsonResponse({ error: 'Method not allowed.' }, { status: 405 }, env, request)
        }

        if (url.pathname === '/' || url.pathname === '/health') {
            const bundled = env.NOTICE_SOURCE === 'bundled'
            const configured =
                bundled ||
                Boolean(
                    env.DISCORD_BOT_TOKEN &&
                    env.DISCORD_CHANNEL_ID &&
                    env.DISCORD_GUILD_ID &&
                    env.NOTICE_UPSTREAM_LIMITER
                )
            return jsonResponse(
                {
                    ok: configured,
                    source: bundled ? 'egoverse' : 'discord',
                    configured,
                    ...(bundled ? {} : { guildId: env.DISCORD_GUILD_ID, channelId: env.DISCORD_CHANNEL_ID })
                },
                { status: configured ? 200 : 503, headers: { 'cache-control': 'no-store' } }
            )
        }

        if (url.pathname === '/notices') {
            return handleNotices(request, env, ctx)
        }

        return jsonResponse({ error: 'Not found.' }, { status: 404 }, env, request)
    }
}
