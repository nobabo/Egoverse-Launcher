const MAX_NOTICE_CARDS = 20
const NOTICE_REQUEST_TIMEOUT_MS = 10_000
const DISCORD_MEDIA_HOSTS = new Set(['cdn.discordapp.com', 'media.discordapp.net'])
export const NOTICE_REFRESH_INTERVAL_MS = 60_000
export const DEFAULT_NOTICE_FEED = 'announcements'
export const NOTICE_FEEDS = Object.freeze({
    [DEFAULT_NOTICE_FEED]: '공지사항',
    maintenance: '점검',
    'patch-notes': '패치노트',
    preview: '미리보기'
})

function asPlainText(value){
    return typeof value === 'string' ? value.trim() : ''
}

export function discordNoticeMediaUrl(value){
    if(typeof value !== 'string' || !URL.canParse(value)){
        return null
    }

    const url = new URL(value)
    return url.protocol === 'https:' && DISCORD_MEDIA_HOSTS.has(url.hostname) &&
        !url.username && !url.password && !url.port ? url.href : null
}

export function discordNoticeMediaKey(value){
    const src = discordNoticeMediaUrl(value)
    if(src == null){
        return null
    }

    const { pathname } = new URL(src)
    return pathname.startsWith('/attachments/') ? pathname : src
}

function normalizeNoticeCard(item){
    if(item == null || typeof item !== 'object'){
        return null
    }

    const content = asPlainText(item.body ?? item.content ?? item.message ?? item.description)
    const title = asPlainText(item.title ?? item.author?.username ?? item.username)
    const imageUrl = discordNoticeMediaUrl(item.imageUrl ?? item.image_url ?? item.attachments?.[0]?.url)
    const media = Array.isArray(item.media) ? item.media.flatMap(entry => {
        const url = discordNoticeMediaUrl(entry?.url)
        if(url == null || (entry.type !== 'image' && entry.type !== 'video')){
            return []
        }
        return [{ type: entry.type, url, label: asPlainText(entry.label) }]
    }) : []
    const hasMedia = media.length > 0 || imageUrl != null
    const mentionOnly = /^@(?:here|everyone)(?:\s+@(?:here|everyone))*$/.test(content)

    if(!hasMedia && (mentionOnly || (title.length === 0 && content.length === 0))){
        return null
    }

    return {
        eyebrow: asPlainText(item.eyebrow ?? item.channelName ?? item.channel_name) || '알림',
        title: title || '새 공지',
        body: content || (hasMedia ? '' : '공지 내용을 확인해 주세요.'),
        imageUrl,
        media,
        publishedAt: asPlainText(item.publishedAt ?? item.published_at ?? item.timestamp) || undefined
    }
}

function normalizeNoticeCards(payload){
    const source = Array.isArray(payload)
        ? payload
        : payload?.notices ?? payload?.messages ?? payload?.cards

    if(!Array.isArray(source)){
        throw new TypeError('Worker 응답에 notices 배열이 없습니다.')
    }

    return source.map(normalizeNoticeCard).filter(Boolean).slice(0, MAX_NOTICE_CARDS)
}

function buildNoticeEndpointUrl(config, feedId){
    if(config?.enabled !== true || !URL.canParse(config.endpointUrl)){
        return null
    }

    const url = new URL(config.endpointUrl)
    if(url.protocol !== 'https:' || url.username || url.password){
        return null
    }

    url.searchParams.delete('refresh')
    url.hash = ''
    if(feedId !== DEFAULT_NOTICE_FEED){
        url.pathname = `${url.pathname.replace(/\/+$/, '')}/${feedId}`
    }
    return url.href
}

export async function refreshNoticeCards(state, { render, force = false }){
    const feedId = state.noticeFeedId
    if(!Object.hasOwn(NOTICE_FEEDS, feedId)){
        return
    }

    const requestUrl = buildNoticeEndpointUrl(state.bootstrap?.appConfig?.discordNotices, feedId)
    const previous = state.noticeFeeds[feedId]
    const sameEndpoint = previous?.requestUrl === requestUrl
    if(sameEndpoint && (previous.loading || (!force && previous.expiresAt > performance.now()))){
        return
    }

    const feed = {
        requestUrl,
        cards: sameEndpoint ? previous.cards : null,
        unavailableChannels: sameEndpoint ? previous.unavailableChannels : [],
        loading: requestUrl != null,
        failed: requestUrl == null
    }
    state.noticeFeeds[feedId] = feed

    function renderActiveFeed(){
        if(state.activeView === 'notices' && state.noticeFeedId === feedId && state.noticeFeeds[feedId] === feed){
            render()
        }
    }

    if(requestUrl == null){
        renderActiveFeed()
        return
    }
    if(feed.cards == null){
        renderActiveFeed()
    }

    try {
        const response = await fetch(requestUrl, {
            headers: { Accept: 'application/json' },
            signal: AbortSignal.timeout(NOTICE_REQUEST_TIMEOUT_MS)
        })
        if(!response.ok){
            throw new Error(`공지 API가 HTTP ${response.status}를 반환했습니다.`)
        }

        const payload = await response.json()
        feed.cards = normalizeNoticeCards(payload)
        feed.unavailableChannels = Array.isArray(payload?.unavailableChannels)
            ? payload.unavailableChannels.filter(label => ['패치노트', '버그 목록', '핫픽스'].includes(label))
            : []
        feed.expiresAt = performance.now() + NOTICE_REFRESH_INTERVAL_MS
    } catch (error) {
        feed.failed = true
        console.error('[공지사항] 목록을 불러오지 못했습니다.', { feedId, error })
    } finally {
        feed.loading = false
        renderActiveFeed()
    }
}
