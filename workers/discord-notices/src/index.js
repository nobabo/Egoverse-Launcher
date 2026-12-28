import { notices } from './notices.js'

const DISCORD_API_BASE_URL = 'https://discord.com/api/v10'
const DISCORD_MEDIA_HOSTS = new Set(['cdn.discordapp.com', 'media.discordapp.net'])
const MAX_NOTICE_LIMIT = 20
const DEFAULT_NOTICE_PATH = '/notices'
const FEED_SOURCES = new Map([
    [DEFAULT_NOTICE_PATH, [{ binding: 'DISCORD_CHANNEL_ID', label: 'DISCORD' }]],
    ['/notices/maintenance', [{ binding: 'DISCORD_MAINTENANCE_CHANNEL_ID', label: '점검' }]],
    [
        '/notices/patch-notes',
        [
            { binding: 'DISCORD_PATCH_NOTES_CHANNEL_ID', label: '패치노트' },
            { binding: 'DISCORD_BUG_LIST_CHANNEL_ID', label: '버그 목록' },
            { binding: 'DISCORD_HOTFIX_CHANNEL_ID', label: '핫픽스' }
        ]
    ],
    ['/notices/preview', [{ binding: 'DISCORD_PREVIEW_CHANNEL_ID', label: '미리보기' }]]
])

const LAUNCHER_ORIGINS = new Set(['http://tauri.localhost', 'https://tauri.localhost', 'tauri://localhost'])
const MAX_COMPONENT_DEPTH = 8
const RASTER_MIME_TYPES = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/gif', 'image/avif'])

function jsonResponse(payload, init = {}) {
    const headers = new Headers(init.headers)
    headers.set('content-type', 'application/json; charset=utf-8')
    headers.set('x-content-type-options', 'nosniff')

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

function discordMediaUrl(value) {
    if (typeof value !== 'string' || !URL.canParse(value)) {
        return null
    }

    const url = new URL(value)
    return url.protocol === 'https:' && DISCORD_MEDIA_HOSTS.has(url.hostname) &&
        !url.username && !url.password && !url.port ? url : null
}

function normalizeMedia(item) {
    const url = discordMediaUrl(item?.url) ?? discordMediaUrl(item?.proxy_url)
    if (url == null) {
        return null
    }

    const contentType = firstText(item.content_type).split(';', 1)[0].trim().toLowerCase()
    const filename = firstText(item.filename, url.pathname)
    const isMp4 = contentType === 'video/mp4' ||
        ((!contentType || contentType === 'application/octet-stream') && /\.mp4$/i.test(filename))
    if (/\.svgz?$/i.test(filename) || /\.svgz?$/i.test(url.pathname)) return null
    const isImage = RASTER_MIME_TYPES.has(contentType) ||
        ((!contentType || contentType === 'application/octet-stream') && /\.(png|jpe?g|webp|gif|avif)$/i.test(filename))

    if (!isMp4 && !isImage) {
        return null
    }

    return { type: isMp4 ? 'video' : 'image', url: url.href, label: firstText(item.description, item.filename) || undefined }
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

function componentText(component, depth = 0) {
    if (depth >= MAX_COMPONENT_DEPTH || component == null || typeof component !== 'object') {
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
        ? component.components.map(child => componentText(child, depth + 1)).filter(Boolean).join('\n')
        : ''

    return firstText(ownText, childText)
}

function componentMedia(component, depth = 0) {
    if (depth >= MAX_COMPONENT_DEPTH || component == null || typeof component !== 'object') {
        return []
    }

    const children = [
        ...(Array.isArray(component.items) ? component.items : []),
        ...(Array.isArray(component.components) ? component.components : []),
        component.accessory
    ]
    return [
        normalizeMedia(component.media),
        normalizeMedia(component.file),
        ...children.flatMap(child => componentMedia(child, depth + 1))
    ].filter(Boolean)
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
            ? source.components.map(component => componentText(component)).filter(Boolean).join('\n')
            : ''
        const pollText = firstText(source.poll?.question?.text)
        const body = firstText(source.content, embedBody(embed), componentTexts, pollText)
        if (body.length > 0) {
            return body
        }

        const attachmentText = Array.isArray(source.attachments)
            ? source.attachments
                  .map((attachment) => firstText(attachment.description, normalizeMedia(attachment) ? '' : attachment.filename))
                  .filter(Boolean)
                  .join('\n')
            : ''
        if (attachmentText.length > 0) {
            return attachmentText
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

function messageMedia(message) {
    for (const source of messageSources(message)) {
        const media = [
            ...(source.attachments ?? []).map((attachment) => normalizeMedia(attachment)),
            ...(source.embeds ?? []).map((embed) =>
                normalizeMedia(embed?.video) ?? normalizeMedia(embed?.image) ?? normalizeMedia(embed?.thumbnail)
            ),
            ...(source.components ?? []).flatMap(component => componentMedia(component))
        ].filter(Boolean)

        if (media.length > 0) {
            const seen = new Set()
            return media.filter(({ url }) => {
                const { pathname } = new URL(url)
                // The CDN and media proxy can both refer to the same attachment.
                const key = pathname.startsWith('/attachments/') ? pathname : url
                if (seen.has(key)) {
                    return false
                }
                seen.add(key)
                return true
            })
        }
    }

    return []
}

function normalizeMessage(message, guildId, channelId, label) {
    const body = messageBody(message)
    const media = messageMedia(message)

    if (body.length === 0 && media.length === 0) {
        return null
    }

    return {
        eyebrow: label,
        title: messageTitle(message),
        body,
        imageUrl: media.find(({ type }) => type === 'image')?.url,
        media: media.length > 0 ? media : undefined,
        url: guildId ? `https://discord.com/channels/${guildId}/${channelId}/${message.id}` : undefined,
        publishedAt: message.timestamp
    }
}

async function fetchDiscordNotices(env, channelId, label, limit) {
    const response = await fetch(`${DISCORD_API_BASE_URL}/channels/${channelId}/messages?limit=${limit}`, {
        redirect: 'manual',
        signal: AbortSignal.timeout(8_000),
        headers: {
            authorization: `Bot ${env.DISCORD_BOT_TOKEN}`,
            accept: 'application/json'
        }
    })

    if (!response.ok) {
        if (response.status >= 300 && response.status < 400) {
            return {
                ok: false,
                status: 502,
                payload: { notices: [], error: 'Discord returned an unexpected redirect.' }
            }
        }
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
    const notices = messages
        .map((message) => normalizeMessage(message, env.DISCORD_GUILD_ID, channelId, label))
        .filter(Boolean)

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

async function cachedChannelNotices(request, env, path, { binding, label }, limit) {
    const channelId = env[binding]
    if (!env.DISCORD_BOT_TOKEN || !/^[0-9]+$/.test(channelId ?? '')) {
        return jsonResponse(
            { notices: [], error: 'The notice channel or bot token is not configured.' },
            { status: 503, headers: { 'cache-control': 'no-store' } }
        )
    }

    const cache = caches.default
    // Ignore all caller query parameters, including refresh from older launchers.
    const url = new URL(path, request.url)
    url.searchParams.set('channel', channelId)
    url.searchParams.set('guild', env.DISCORD_GUILD_ID ?? '')
    url.searchParams.set('limit', String(limit))
    const cacheKey = new Request(url.toString())
    const cachedResponse = await cache.match(cacheKey)
    if (cachedResponse != null) {
        return cachedResponse
    }

    if (env.NOTICE_UPSTREAM_LIMITER == null) {
        return jsonResponse({ notices: [], error: 'Notice rate limiter is not configured.' }, { status: 503 })
    }
    const { success } = await env.NOTICE_UPSTREAM_LIMITER.limit({ key: 'discord-notices:' + channelId })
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
        result = await fetchDiscordNotices(env, channelId, label, limit)
    } catch {
        result = {
            ok: false,
            status: 502,
            payload: { notices: [], error: 'Discord notices are temporarily unavailable.' }
        }
    }
    const retrySeconds = Number(result.retryAfter)
    const ttl = result.ok
        ? Math.min(positiveInteger(env.CACHE_TTL_SECONDS, 60), 3600)
        : result.status === 429
          ? (Number.isFinite(retrySeconds) && retrySeconds > 0 ? Math.min(Math.ceil(retrySeconds), 3600) : 60)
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

async function handleNotices(request, env, path, sources) {
    if (env.NOTICE_SOURCE === 'bundled') {
        return jsonResponse(
            { notices: path === DEFAULT_NOTICE_PATH ? notices : [], source: 'egoverse' },
            { headers: { 'cache-control': 'public, max-age=60' } }
        )
    }

    const limit = clampNoticeLimit(env.NOTICE_LIMIT)
    if (sources.length === 1) {
        return cachedChannelNotices(request, env, path, sources[0], limit)
    }

    const responses = await Promise.all(
        sources.map((source) => cachedChannelNotices(request, env, path, source, limit))
    )
    if (responses.every((response) => !response.ok)) {
        return responses[0]
    }

    const available = await Promise.all(responses.filter((response) => response.ok).map((response) => response.json()))
    const unavailableChannels = sources.filter((_, index) => !responses[index].ok).map(({ label }) => label)
    const merged = available
        .flatMap((payload) => payload.notices)
        .sort((a, b) => (Date.parse(b.publishedAt) || 0) - (Date.parse(a.publishedAt) || 0))
        .slice(0, limit)

    return jsonResponse(
        {
            source: 'discord',
            channelIds: available.map((payload) => payload.channelId),
            notices: merged,
            ...(unavailableChannels.length > 0 ? { unavailableChannels } : {})
        },
        { headers: { 'cache-control': 'no-store' } }
    )
}

export default {
    async fetch(request, env) {
        const origin = request.headers.get('origin')
        if (origin !== null && !LAUNCHER_ORIGINS.has(origin)) {
            return jsonResponse({ error: 'Origin not allowed.' }, { status: 403, headers: { 'cache-control': 'no-store', vary: 'Origin' } })
        }
        const response = request.method === 'OPTIONS'
            ? new Response(null, { status: 204 })
            : await handleRequest(request, env)
        // Decorate a copy after cache lookup. Shared Discord responses must not carry a caller's origin.
        const headers = new Headers(response.headers)
        headers.delete('access-control-allow-origin')
        headers.set('x-content-type-options', 'nosniff')
        headers.append('vary', 'Origin')
        if (origin !== null) {
            headers.set('access-control-allow-origin', origin)
            headers.set('access-control-allow-methods', 'GET, OPTIONS')
            headers.set('access-control-allow-headers', 'content-type')
        }
        return new Response(response.body, { status: response.status, headers })
    }
}

async function handleRequest(request, env) {
    const url = new URL(request.url)

    if (request.method !== 'GET') {
        return jsonResponse({ error: 'Method not allowed.' }, { status: 405 })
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

    const sources = FEED_SOURCES.get(url.pathname)
    if (sources != null) {
        return handleNotices(request, env, url.pathname, sources)
    }

    return jsonResponse({ error: 'Not found.' }, { status: 404 })
}
