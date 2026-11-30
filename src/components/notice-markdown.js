import { Marked } from '../vendor/marked/marked.esm.js'
import { discordNoticeMediaKey } from '../services/notices.js'
import { el } from './dom.js'
import { renderNoticeMediaButton } from './notice-media.js'

const markdown = new Marked({ gfm: true, breaks: true })
const MAX_MARKDOWN_LENGTH = 32_000

function httpsUrl(value){
    if(typeof value !== 'string' || !URL.canParse(value)){
        return null
    }

    const url = new URL(value)
    return url.protocol === 'https:' && !url.username && !url.password && !url.port ? url : null
}

function renderTable(token, attachments){
    return el('div', { className: 'notice-markdown__table' },
        el('table', {},
            el('thead', {},
                el('tr', {}, token.header.map(cell => el('th', { attrs: { scope: 'col' } }, renderTokens(cell.tokens, attachments))))
            ),
            el('tbody', {}, token.rows.map(row =>
                el('tr', {}, row.map(cell => el('td', {}, renderTokens(cell.tokens, attachments))))
            ))
        )
    )
}

function renderToken(token, attachments){
    switch(token.type){
    case 'space':
        return null
    case 'heading':
        return el(`h${Math.min(token.depth + 3, 6)}`, {}, renderTokens(token.tokens, attachments))
    case 'paragraph':
        return el('p', {}, renderTokens(token.tokens, attachments))
    case 'blockquote':
        return el('blockquote', {}, renderTokens(token.tokens, attachments))
    case 'list':
        return el(token.ordered ? 'ol' : 'ul', { attrs: { start: token.ordered ? token.start : null } },
            token.items.map(item => el('li', {},
                item.task ? (item.checked ? '☑ ' : '☐ ') : null,
                renderTokens(item.tokens, attachments)
            ))
        )
    case 'table':
        return renderTable(token, attachments)
    case 'strong':
        return el(token.raw.startsWith('__') ? 'u' : 'strong', {}, renderTokens(token.tokens, attachments))
    case 'em':
        return el('em', {}, renderTokens(token.tokens, attachments))
    case 'del':
        return el('del', {}, renderTokens(token.tokens, attachments))
    case 'code':
        return el('pre', {}, el('code', { text: token.text }))
    case 'codespan':
        return el('code', { text: token.text })
    case 'link': {
        const url = httpsUrl(token.href)
        const label = renderTokens(token.tokens, attachments)
        if(url == null){
            return label
        }
        const attachment = attachments.get(discordNoticeMediaKey(url.href))
        const type = attachment?.type ?? linkedMediaType(url.pathname)
        if(type != null){
            const filename = (token.text === token.href ? '' : label.textContent) || attachment?.label
            const mediaButton = renderNoticeMediaButton({ type, url: attachment?.url ?? url.href, label: filename }, {
                imageClassName: 'notice-markdown__image'
            })
            if(mediaButton != null){
                return mediaButton
            }
        }
        for(const button of label.querySelectorAll('.notice-media-trigger--image')){
            button.replaceWith(button.firstElementChild)
        }
        return el('button', {
            className: 'notice-markdown__link',
            attrs: { type: 'button', title: url.href },
            dataset: { externalUrl: url.href }
        }, label)
    }
    case 'image': {
        const attachment = attachments.get(discordNoticeMediaKey(token.href))
        return renderNoticeMediaButton({
            type: attachment?.type ?? 'image',
            url: attachment?.url ?? token.href,
            label: token.text || attachment?.label
        }, {
            imageClassName: 'notice-markdown__image', tooltip: token.title
        }) ?? token.text
    }
    case 'hr':
    case 'br':
        return el(token.type)
    // Raw HTML and any other unfamiliar markup are displayed as text.
    default:
        return token.tokens ? renderTokens(token.tokens, attachments) : token.text ?? token.raw
    }
}

function linkedMediaType(path){
    if(/\.mp4$/i.test(path)){
        return 'video'
    }
    return /\.(?:avif|bmp|gif|jpe?g|png|webp)$/i.test(path) ? 'image' : null
}

function renderTokens(tokens, attachments){
    const rendered = document.createDocumentFragment()
    for(const token of tokens){
        const node = renderToken(token, attachments)
        if(node != null){
            rendered.append(node)
        }
    }
    return rendered
}

export function renderNoticeMarkdown(text, media = []){
    if(text.length <= MAX_MARKDOWN_LENGTH){
        try {
            const attachments = new Map(media.flatMap(item => {
                const key = discordNoticeMediaKey(item.url)
                return key == null ? [] : [[key, item]]
            }))
            return el('div', { className: 'notice-card__body' }, renderTokens(markdown.lexer(text), attachments))
        } catch {
            // An unparseable or deeply nested post is still readable.
        }
    }
    return el('div', { className: 'notice-card__body notice-card__body--plain', text })
}
