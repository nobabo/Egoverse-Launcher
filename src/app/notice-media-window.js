import { el } from '../components/dom.js'
import { discordNoticeMediaUrl } from '../services/notices.js'
import { convertFileSrc, invoke } from '../vendor/tauri/core.js'

const { type, url, label } = window.__EGOVERSE_NOTICE_MEDIA__ ?? {}
const viewport = document.getElementById('notice-media-viewport')
const src = discordNoticeMediaUrl(url)

function showStatus(text){
    viewport.replaceChildren(el('p', { attrs: { role: 'status' }, text }))
}

function playVideo(source, onFailure){
    const video = el('video', { attrs: { controls: '', autoplay: '', preload: 'metadata', 'aria-label': label } })
    function fail(){
        if(!viewport.contains(video)){
            return
        }
        video.pause()
        video.removeAttribute('src')
        video.load()
        void onFailure()
    }
    video.addEventListener('error', fail, { once: true })
    video.addEventListener('loadedmetadata', () => {
        if(video.videoWidth === 0){
            fail()
        }
    }, { once: true })
    viewport.replaceChildren(video)
    video.src = source
}

async function playCompatibleVideo(){
    showStatus('동영상을 호환 형식으로 변환하고 있습니다.')
    try {
        const path = await invoke('prepare_notice_video', { url: src })
        playVideo(convertFileSrc(path), () => showStatus('변환한 동영상을 재생할 수 없습니다.'))
    } catch (error) {
        showStatus(error?.message || '동영상을 호환 형식으로 변환할 수 없습니다.')
    }
}

if(src == null || (type !== 'image' && type !== 'video')){
    showStatus('공지 첨부를 열 수 없습니다.')
} else if(type === 'video'){
    playVideo(src, playCompatibleVideo)
} else {
    const toolbar = document.getElementById('notice-media-toolbar')
    const zoom = document.getElementById('notice-media-zoom')
    const image = el('img', { attrs: { alt: label || '공지 이미지', referrerpolicy: 'no-referrer' } })
    image.addEventListener('error', () => showStatus('이미지를 불러오지 못했습니다.'), { once: true })
    image.addEventListener('load', () => {
        toolbar.hidden = false
        zoom.disabled = false
    }, { once: true })
    zoom.addEventListener('click', () => {
        const original = viewport.classList.toggle('notice-media-window__viewport--original')
        zoom.setAttribute('aria-pressed', String(original))
    })
    viewport.append(image)
    image.src = src
}
