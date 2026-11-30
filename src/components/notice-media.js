import { discordNoticeMediaUrl } from '../services/notices.js'
import { el, iconImage } from './dom.js'

export function renderNoticeMediaButton({ type, url, label }, { imageClassName, tooltip, fallbackLabel } = {}){
    const src = discordNoticeMediaUrl(url)
    if(src == null || (type !== 'image' && type !== 'video')){
        return null
    }

    const isVideo = type === 'video'
    const action = isVideo ? '동영상 재생' : '이미지 원본 보기'
    const name = label || fallbackLabel
    const description = name ? `${action} (${name})` : action
    const content = isVideo
        ? [iconImage('./assets/play.svg'), el('span', { text: label || action })]
        : el('img', {
            className: imageClassName,
            attrs: { src, alt: label || '', title: tooltip, loading: 'lazy', referrerpolicy: 'no-referrer' }
        })

    return el('button', {
        className: `notice-media-trigger notice-media-trigger--${type}`,
        attrs: { type: 'button', 'aria-label': description, title: description },
        dataset: { noticeMediaType: type, noticeMediaUrl: src, noticeMediaLabel: name }
    }, content)
}
