import { el } from '../components/dom.js'
import { renderNoticeMarkdown } from '../components/notice-markdown.js'
import { renderNoticeMediaButton } from '../components/notice-media.js'
import { viewHeader } from '../components/terminal.js'
import { DEFAULT_NOTICE_FEED, NOTICE_FEEDS, discordNoticeMediaKey } from '../services/notices.js'

function asPlainText(value){
    return typeof value === 'string' ? value.trim() : ''
}

function configuredFallbackCards(state){
    const fallbackCards = state.bootstrap?.appConfig?.discordNotices?.fallbackCards

    return Array.isArray(fallbackCards) && fallbackCards.length > 0
        ? fallbackCards
        : []
}

function formatPublishedAt(value){
    const rawValue = asPlainText(value)

    if(rawValue.length === 0){
        return ''
    }

    const date = new Date(rawValue)

    if(Number.isNaN(date.getTime())){
        return ''
    }

    return new Intl.DateTimeFormat('ko-KR', {
        dateStyle: 'medium',
        timeStyle: 'short'
    }).format(date)
}

function noticeCard(card){
    const eyebrow = asPlainText(card.eyebrow) || '알림'
    const title = asPlainText(card.title) || '공지사항'
    const media = card.media?.length > 0 ? card.media : [{ type: 'image', url: card.imageUrl }]
    const body = asPlainText(card.body)
    const renderedBody = body ? renderNoticeMarkdown(body, media) : null
    const inlineMedia = new Set(Array.from(renderedBody?.querySelectorAll('[data-notice-media-url]') ?? [],
        button => discordNoticeMediaKey(button.dataset.noticeMediaUrl)))
    const mediaButtons = media.filter(item => !inlineMedia.has(discordNoticeMediaKey(item.url)))
        .map(item => renderNoticeMediaButton(item, {
            imageClassName: 'notice-card__image', fallbackLabel: title
        })).filter(Boolean)
    const publishedAt = formatPublishedAt(card.publishedAt)

    return el('article', { className: 'notice-card' },
        mediaButtons.length > 0 ? el('div', { className: 'notice-card__media' }, mediaButtons) : null,
        el('div', { className: 'notice-card__content' },
            el('div', { className: 'notice-card__meta' },
                el('span', { className: 'terminal-kicker', text: eyebrow }),
                publishedAt.length > 0
                    ? el('time', {
                        className: 'notice-card__time',
                        text: publishedAt,
                        attrs: { datetime: asPlainText(card.publishedAt) }
                    })
                    : null
            ),
            el('h3', { className: 'notice-card__title', text: title }),
            renderedBody ?? (mediaButtons.length === 0 ? renderNoticeMarkdown('공지 내용을 불러오는 중입니다.') : null)
        )
    )
}

function noticeFeedButtons(selectedFeed){
    return el('div', { className: 'notice-feeds', attrs: { role: 'group', 'aria-label': '공지 분류' } },
        Object.entries(NOTICE_FEEDS).map(([feedId, label]) =>
            el('button', {
                className: 'notice-feed',
                attrs: { type: 'button', 'aria-pressed': feedId === selectedFeed, 'aria-controls': 'notice-feed-content' },
                dataset: { noticeFeed: feedId },
                text: label
            })
        )
    )
}

function noticeFeedStatus(feed, feedId){
    if(feed?.failed){
        return el('div', { className: 'notice-feedback' },
            el('p', {
                attrs: { role: 'status' },
                text: '최신 글을 불러오지 못했습니다.'
            }),
            el('button', {
                className: 'notice-feed',
                attrs: { type: 'button' },
                dataset: { noticeFeed: feedId },
                text: '다시 시도'
            })
        )
    }

    if(feed?.unavailableChannels?.length){
        return el('p', {
            className: 'notice-feedback',
            attrs: { role: 'status' },
            text: `${feed.unavailableChannels.join(', ')} 채널의 글을 불러오지 못했습니다.`
        })
    }

    return null
}

export function renderNoticesView(state){
    const { noticeFeedId } = state
    const feed = state.noticeFeeds[noticeFeedId]
    const fallbackCards = feed?.failed && noticeFeedId === DEFAULT_NOTICE_FEED ? configuredFallbackCards(state) : []
    const cards = feed?.cards ?? fallbackCards
    const pending = feed == null || (feed.loading && feed.cards == null)
    const emptyMessage = pending
        ? '글을 불러오는 중입니다.'
        : feed?.unavailableChannels?.length
            ? '불러온 채널에 등록된 글이 없습니다.'
            : '아직 등록된 글이 없습니다.'

    return el('section', { className: 'terminal-view content-page notices-view' },
        viewHeader('공지사항', '// NOTICES'),
        el('div', { className: 'notice-toolbar' },
            noticeFeedButtons(noticeFeedId),
            feed?.cards != null
                ? el('span', { className: 'content-page__count', text: `${cards.length}건` })
                : null
        ),
        el('div', {
            className: 'notice-feed-content',
            attrs: { id: 'notice-feed-content', 'aria-busy': pending }
        },
            noticeFeedStatus(feed, noticeFeedId),
            cards.length > 0
                ? el('div', { className: 'notice-list' }, cards.map(noticeCard))
                : !feed?.failed
                    ? el('p', { className: 'notice-empty', attrs: { role: 'status' }, text: emptyMessage })
                    : null
        )
    )
}
